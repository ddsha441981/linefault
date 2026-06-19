#![feature(rustc_private)]
#![warn(unused_extern_crates)]

dylint_linting::dylint_library!();

extern crate rustc_hir;
extern crate rustc_lint;
extern crate rustc_middle;
extern crate rustc_session;
extern crate rustc_span;

use rustc_lint::{LateContext, LateLintPass};
use rustc_middle::ty;
use rustc_middle::ty::layout::LayoutOf;
use rustc_session::{declare_lint, declare_lint_pass};
use rustc_span::Span;

declare_lint! {
    /// ### What it does
    /// Detects potential cache-line false sharing risks in concurrent structs (between two primitives).
    pub LINEFAULT,
    Warn,
    "detects cache-line false sharing risk in concurrent structs"
}

declare_lint! {
    /// ### What it does
    /// Detects cache-line false sharing risk between a concurrency primitive and any other data field.
    pub LINEFAULT_GUARDED_DATA,
    Allow,
    "detects cache-line false sharing risk between a primitive and a non-primitive field"
}

declare_lint_pass!(Linefault => [LINEFAULT, LINEFAULT_GUARDED_DATA]);

#[unsafe(no_mangle)]
pub fn register_lints(_sess: &rustc_session::Session, lint_store: &mut rustc_lint::LintStore) {
    lint_store.register_lints(&[&LINEFAULT, &LINEFAULT_GUARDED_DATA]);
    lint_store.register_late_pass(|_| Box::new(Linefault));
}

fn get_cache_line_size(arch: &str) -> u64 {
    match arch {
        "x86_64" | "aarch64" | "powerpc64le" | "powerpc64" => 128,
        "arm" | "mips" | "mips64" | "sparc" | "sparcv9" | "hexagon" => 32,
        "m68k" => 16,
        "s390x" => 256,
        _ => 64,
    }
}

fn is_concurrency_primitive(cx: &rustc_lint::LateContext<'_>, ty: ty::Ty<'_>) -> bool {
    if let ty::Adt(adt_def, _) = ty.kind() {
        let def_id = adt_def.did();
        let path = cx.tcx.def_path_str(def_id);
        let known_paths = [
            "core::sync::atomic::Atomic",
            "std::sync::atomic::Atomic",
            "std::sync::Mutex",
            "std::sync::RwLock",
            "core::sync::Mutex",
            "core::sync::RwLock",
            "parking_lot::Mutex",
            "parking_lot::RwLock",
        ];
        if known_paths.iter().any(|&p| path == p) {
            return true;
        }
    }
    false
}

impl<'tcx> LateLintPass<'tcx> for Linefault {
    fn check_item(&mut self, cx: &rustc_lint::LateContext<'tcx>, item: &'tcx rustc_hir::Item<'tcx>) {
        if let rustc_hir::ItemKind::Struct(_, hir_generics, variant_data) = &item.kind {
            let def_id = item.owner_id.to_def_id();
            
            let mut has_generics = false;
            let mut unsupported_const = false;

            for param in hir_generics.params {
                has_generics = true;
                if let rustc_hir::GenericParamKind::Const { .. } = param.kind {
                    unsupported_const = true;
                }
            }

            if unsupported_const {
                return;
            }

            let dummy_args = ty::GenericArgs::for_item(cx.tcx, def_id, |param, _| {
                match param.kind {
                    ty::GenericParamDefKind::Type { .. } => cx.tcx.types.unit.into(),
                    ty::GenericParamDefKind::Lifetime => cx.tcx.lifetimes.re_erased.into(),
                    ty::GenericParamDefKind::Const { .. } => cx.tcx.consts.true_.into(),
                }
            });

            let ty = cx.tcx.type_of(def_id).instantiate(cx.tcx, dummy_args);
            
            let layout = match cx.layout_of(ty) {
                Ok(layout) => layout,
                Err(_) => return, // Could not compute layout
            };

            let arch_str = cx.tcx.sess.target.arch.to_string();
            let cache_line_size = get_cache_line_size(&arch_str);
            let struct_align = layout.align.abi.bytes();

            use rustc_middle::ty::TypeVisitableExt;
            let mut primitives: Vec<(usize, String, u64, Span, bool)> = Vec::new();
            let mut all_fields: Vec<(usize, String, u64, Span, bool)> = Vec::new();

            for (idx, field_def) in variant_data.fields().iter().enumerate() {
                let field_ty_unsubst = cx.tcx.type_of(field_def.def_id).instantiate_identity();
                let depends_on_t = field_ty_unsubst.has_param();
                let field_ty = cx.tcx.type_of(field_def.def_id).instantiate(cx.tcx, dummy_args);
                let offset = layout.fields.offset(idx).bytes();
                
                let is_prim = is_concurrency_primitive(cx, field_ty);
                if is_prim {
                    primitives.push((idx, field_def.ident.name.to_string(), offset, field_def.span, depends_on_t));
                }
                all_fields.push((idx, field_def.ident.name.to_string(), offset, field_def.span, depends_on_t));
            }

            let get_confidence_msg = |d1: bool, d2: bool| -> (String, String) {
                let type_confidence = if has_generics && (d1 || d2) {
                    "[Type Confidence: Estimate (T substituted)]".to_string()
                } else {
                    "[Type Confidence: High]".to_string()
                };

                let align_confidence = if struct_align >= cache_line_size {
                    "[Alignment: Confirmed]".to_string()
                } else {
                    "[Alignment: Unconfirmed]".to_string()
                };
                
                (type_confidence, align_confidence)
            };

            let get_help_msg = |s_align: u64, c_size: u64| -> String {
                if s_align < c_size {
                    format!("Struct alignment is {}, which is less than cache line size {}. Offset spacing is not guaranteed unless the struct is aligned. Consider adding `#[repr(align({}))]` to the struct itself.", s_align, c_size, c_size)
                } else {
                    format!("Wrap this field's type in a struct with `#[repr(align({}))]`, or insert manual padding bytes before it", c_size)
                }
            };

            // 1. Check LINEFAULT (Primitive vs Primitive)
            for i in 0..primitives.len() {
                for j in (i + 1)..primitives.len() {
                    let (_, name1, offset1, _, depends1) = &primitives[i];
                    let (_, name2, offset2, span2, depends2) = &primitives[j];

                    let line1 = offset1 / cache_line_size;
                    let line2 = offset2 / cache_line_size;

                    if line1 == line2 {
                        let (type_conf, align_conf) = get_confidence_msg(*depends1, *depends2);
                        let msg = format!("{} {} Heuristic: fields `{}` and `{}` may false-share a cache line (offsets {}, {}, line={} bytes). This is a structural heuristic and not a guaranteed false-sharing issue.", type_conf, align_conf, name1, name2, offset1, offset2, cache_line_size);
                        
                        clippy_utils::diagnostics::span_lint_and_help(
                            cx, LINEFAULT, item.span, msg, Some(*span2), get_help_msg(struct_align, cache_line_size)
                        );
                    }
                }
            }

            // 2. Check LINEFAULT_GUARDED_DATA (Primitive vs Non-Primitive)
            for i in 0..primitives.len() {
                for j in 0..all_fields.len() {
                    let (idx1, name1, offset1, _, depends1) = &primitives[i];
                    let (idx2, name2, offset2, span2, depends2) = &all_fields[j];

                    if idx1 == idx2 {
                        continue;
                    }
                    
                    if primitives.iter().any(|(idx, _, _, _, _)| idx == idx2) {
                        continue;
                    }

                    let line1 = offset1 / cache_line_size;
                    let line2 = offset2 / cache_line_size;

                    if line1 == line2 {
                        let (type_conf, align_conf) = get_confidence_msg(*depends1, *depends2);
                        let msg = format!("{} {} Heuristic: Lock primitive `{}` and data field `{}` may false-share a cache line (offsets {}, {}, line={} bytes). This is the guarded_data variant.", type_conf, align_conf, name1, name2, offset1, offset2, cache_line_size);
                        
                        clippy_utils::diagnostics::span_lint_and_help(
                            cx, LINEFAULT_GUARDED_DATA, item.span, msg, Some(*span2), get_help_msg(struct_align, cache_line_size)
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn ui() {
    dylint_testing::ui_test(env!("CARGO_PKG_NAME"), "ui");
}
