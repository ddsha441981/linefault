use rustc_middle::ty::{self, Ty, TyCtxt};
use rustc_hir::def_id::DefId;
use rustc_lint::LateContext;
use rustc_span::Span;

/// v0.6.0 A4: a review-only `CachePadded<T>` field-wrap fix for an **intra-struct**
/// false-sharing lint (LF200/201/202/203, GUARDED_DATA).
///
/// # Why not `#[repr(align(N))]`?
/// These lints detect two hot fields sharing a cache line *inside one struct instance*.
/// Aligning the whole struct only moves its start address to a cache-line boundary — the two
/// fields keep their relative offsets and keep false-sharing. See
/// `plan/findings_v0.6.0_autofix_review.md` (F1). The correct remedy is per-field padding:
/// wrapping the lower-offset hot field in `CachePadded` pushes the rest of the cluster onto
/// the next cache line.
///
/// # Why `MaybeIncorrect` (never auto-applied)?
/// Rewriting a field's type is **not** a single-span change (F2):
/// - every construction site `Foo { f: T::new() }` must become `CachePadded::new(T::new())`;
/// - `crossbeam-utils` may not be a dependency yet.
/// So the caller emits this as `Applicability::MaybeIncorrect` plus explanatory notes; it
/// shows in the IDE / `--broken-code` but `cargo fix` will not apply it silently.
pub struct CachePaddedFix {
    /// Span of the field's **type** (`AtomicU64` in `counter: AtomicU64`) to replace.
    pub ty_span: Span,
    /// Replacement text, e.g. `crossbeam_utils::CachePadded<AtomicU64>`.
    pub replacement: String,
    /// The field being padded (for the human-readable note).
    pub field_name: String,
}

/// Build a `CachePadded<T>` wrap for the top-level struct field at `field_index`.
///
/// `field_index` is the top-level field index (`StructRiskInfo::valid_primitives.0`, which is
/// always the outermost field even for nested primitives). Pass the **lowest-offset** hot
/// field so the wrap shifts the rest of the cluster out of the shared line.
///
/// Returns `None` (lint still fires, just no suggestion) when:
/// - `def_id` is not a local struct (enum variants can't be targeted this way, and remote
///   defs have no editable source);
/// - the field type span is not real source (macro expansion) or can't be snippeted;
/// - the field is already wrapped in `CachePadded` (idempotency — no double-wrap).
pub fn cache_padded_fix<'tcx>(
    cx: &LateContext<'tcx>,
    def_id: DefId,
    field_index: usize,
) -> Option<CachePaddedFix> {
    let local = def_id.as_local()?;
    let rustc_hir::Node::Item(item) = cx.tcx.hir_node_by_def_id(local) else {
        return None;
    };
    // Only real structs. Enum layout fixes would need per-variant field wrapping and the lint
    // anchors on a variant span, so bail — lint only.
    let rustc_hir::ItemKind::Struct(_, _, variant_data) = &item.kind else {
        return None;
    };
    let field = variant_data.fields().get(field_index)?;
    let ty_span = field.ty.span;
    if ty_span.from_expansion() {
        return None;
    }
    let ty_snip = clippy_utils::source::snippet_opt(cx, ty_span)?;
    // Idempotency: already padded → don't suggest wrapping it again.
    if ty_snip.contains("CachePadded") {
        return None;
    }
    Some(CachePaddedFix {
        ty_span,
        replacement: format!("crossbeam_utils::CachePadded<{}>", ty_snip),
        field_name: field.ident.to_string(),
    })
}

/// Recursively peels transparent wrappers (like Arc, Box, Rc, RefCell, Cell, Option)
/// and resolves to the innermost ADT type. Uses depth guard to prevent stack overflow.
pub fn peel_transparent_wrappers<'tcx>(
    tcx: TyCtxt<'tcx>,
    ty: Ty<'tcx>,
    depth: usize,
    max_nesting_depth: usize,
) -> Ty<'tcx> {
    if depth >= max_nesting_depth {
        return ty;
    }

    let mut current_ty = ty;

    // First peel standard references (& and &mut)
    if let ty::Ref(_, peeled, _) = current_ty.kind() {
        current_ty = *peeled;
    }

    if let ty::Adt(adt_def, args) = current_ty.kind() {
        let path = tcx.def_path_str(adt_def.did());

        // Check if it's a known transparent wrapper
        if path == "alloc::sync::Arc"
            || path == "std::sync::Arc"
            || path == "alloc::boxed::Box"
            || path == "std::boxed::Box"
            || path == "alloc::rc::Rc"
            || path == "std::rc::Rc"
            || path == "core::cell::RefCell"
            || path == "std::cell::RefCell"
            || path == "core::cell::Cell"
            || path == "std::cell::Cell"
            || path == "core::option::Option"
            || path == "std::option::Option"
        {
            // Extract the first generic type argument `T`
            if let Some(inner_t) = args.get(0).and_then(|a| a.as_type()) {
                return peel_transparent_wrappers(tcx, inner_t, depth + 1, max_nesting_depth);
            }
        }
    }

    current_ty
}
