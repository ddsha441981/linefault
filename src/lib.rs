#![feature(rustc_private)]
#![warn(unused_extern_crates)]

dylint_linting::dylint_library!();

extern crate rustc_hir;
extern crate rustc_lint;
extern crate rustc_middle;
extern crate rustc_session;
extern crate rustc_span;

use rustc_lint::LateLintPass;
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

declare_lint! {
    /// ### What it does
    /// Detects cache-line false sharing risk within arrays of concurrent primitives.
    pub LINEFAULT_ARRAY_SHARDING,
    Warn,
    "detects cache-line false sharing risk within arrays of concurrent primitives"
}

declare_lint_pass!(Linefault => [LINEFAULT, LINEFAULT_GUARDED_DATA, LINEFAULT_ARRAY_SHARDING]);

#[unsafe(no_mangle)]
pub fn register_lints(_sess: &rustc_session::Session, lint_store: &mut rustc_lint::LintStore) {
    lint_store.register_lints(&[&LINEFAULT, &LINEFAULT_GUARDED_DATA, &LINEFAULT_ARRAY_SHARDING]);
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

fn get_primitives_recursive<'tcx>(
    cx: &rustc_lint::LateContext<'tcx>,
    ty: ty::Ty<'tcx>,
    base_offset: u64,
    name_prefix: String,
    span: Span,
    depends_on_t: bool,
    visited: &mut std::collections::HashSet<rustc_span::def_id::DefId>,
    depth: usize,
) -> Vec<(usize, String, u64, Span, bool)> {
    if depth > 5 {
        return vec![(0, name_prefix, base_offset, span, depends_on_t)];
    }

    if ty.is_freeze(cx.tcx, rustc_middle::ty::TypingEnv::fully_monomorphized()) {
        return vec![];
    }

    let layout = match cx.layout_of(ty) {
        Ok(l) => l,
        Err(_) => return vec![(0, name_prefix, base_offset, span, depends_on_t)],
    };

    let mut results = Vec::new();

    if let ty::Adt(adt_def, args) = ty.kind() {
        let def_id = adt_def.did();
        if !visited.insert(def_id) {
            return vec![];
        }

        // Priority 1 Fix: Stop recursing into external ADTs (std, core, parking_lot).
        // This treats them as leaf primitives and prevents leaking internal fields like `.v` or `futex`.
        if !def_id.is_local() {
            visited.remove(&def_id);
            return vec![(0, name_prefix, base_offset, span, depends_on_t)];
        }

        let path = cx.tcx.def_path_str(def_id);
        if path == "core::cell::UnsafeCell" || path == "std::cell::UnsafeCell" {
            visited.remove(&def_id);
            return vec![(0, name_prefix, base_offset, span, depends_on_t)];
        }

        if adt_def.is_struct() {
            let variant = adt_def.non_enum_variant();
            let mut found_any = false;
            
            for (f_idx, field) in variant.fields.iter().enumerate() {
                let field_ty = field.ty(cx.tcx, args);
                if !field_ty.is_freeze(cx.tcx, rustc_middle::ty::TypingEnv::fully_monomorphized()) {
                    found_any = true;
                    let field_offset = layout.fields.offset(f_idx).bytes();
                    
                    let new_offset = base_offset + field_offset;
                    let new_name = format!("{}.{}", name_prefix, field.name);
                    results.extend(get_primitives_recursive(
                        cx, field_ty, new_offset, new_name, span, depends_on_t, visited, depth + 1
                    ));
                }
            }
            
            if !found_any {
                results.push((0, name_prefix, base_offset, span, depends_on_t));
            }
        } else {
            results.push((0, name_prefix, base_offset, span, depends_on_t));
        }

        visited.remove(&def_id);
    } else if let ty::Tuple(tys) = ty.kind() {
        for (f_idx, field_ty) in tys.iter().enumerate() {
            if !field_ty.is_freeze(cx.tcx, rustc_middle::ty::TypingEnv::fully_monomorphized()) {
                let field_offset = layout.fields.offset(f_idx).bytes();
                let new_offset = base_offset + field_offset;
                let new_name = format!("{}.{}", name_prefix, f_idx);
                results.extend(get_primitives_recursive(
                    cx, field_ty, new_offset, new_name, span, depends_on_t, visited, depth + 1
                ));
            }
        }
    } else {
        results.push((0, name_prefix, base_offset, span, depends_on_t));
    }

    results
}

fn adt_has_sync_rescue(tcx: rustc_middle::ty::TyCtxt<'_>, adt_def_id: rustc_hir::def_id::DefId) -> bool {
    let Some(sync_trait) = tcx.lang_items().sync_trait() else {
        return false;
    };

    tcx.all_impls(sync_trait).any(|impl_def_id| {
        matches!(
            tcx.type_of(impl_def_id).skip_binder().kind(),
            rustc_middle::ty::Adt(def, _) if def.did() == adt_def_id
        )
    })
}

fn is_cell_or_refcell(tcx: rustc_middle::ty::TyCtxt<'_>, def_id: rustc_hir::def_id::DefId) -> bool {
    matches!(
        tcx.def_path_str(def_id).as_str(),
        "core::cell::Cell" | "std::cell::Cell"
            | "core::cell::RefCell" | "std::cell::RefCell"
            | "alloc::rc::Rc" | "std::rc::Rc"
    )
}

fn field_is_definitely_not_sync<'tcx>(tcx: rustc_middle::ty::TyCtxt<'tcx>, ty: rustc_middle::ty::Ty<'tcx>) -> bool {
    match ty.kind() {
        rustc_middle::ty::Adt(def, _) if is_cell_or_refcell(tcx, def.did()) => true,
        rustc_middle::ty::Adt(def, args) => {
            if adt_has_sync_rescue(tcx, def.did()) {
                false
            } else {
                def.all_fields().any(|f| field_is_definitely_not_sync(tcx, f.ty(tcx, args)))
            }
        }
        rustc_middle::ty::Array(elem_ty, _) | rustc_middle::ty::Slice(elem_ty) => {
            field_is_definitely_not_sync(tcx, *elem_ty)
        }
        rustc_middle::ty::Tuple(tys) => tys.iter().any(|t| field_is_definitely_not_sync(tcx, t)),
        _ => false,
    }
}

// fn is_cell_or_refcell(tcx: rustc_middle::ty::TyCtxt<'_>, def_id: rustc_hir::def_id::DefId) -> bool {
//     let name_symbol = tcx.item_name(def_id);
//     let name = name_symbol.as_str();
//     name == "Cell" || name == "RefCell" || name == "Rc" || name == "RcCell"
// }

// fn field_is_definitely_not_sync<'tcx>(tcx: rustc_middle::ty::TyCtxt<'tcx>, ty: rustc_middle::ty::Ty<'tcx>) -> bool {
//     match ty.kind() {
//         rustc_middle::ty::Adt(def, _) if is_cell_or_refcell(tcx, def.did()) => true,
//         rustc_middle::ty::Adt(def, args) => {
//             if adt_has_sync_rescue(tcx, def.did()) {
//                 false
//             } else {
//                 def.all_fields().any(|f| field_is_definitely_not_sync(tcx, f.ty(tcx, args)))
//             }
//         }
//         _ => false,
//     }
// }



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

            let arch_str = cx.tcx.sess.target.arch.to_string();
            let cache_line_size = get_cache_line_size(&arch_str);

            let dummy_args = ty::GenericArgs::for_item(cx.tcx, def_id, |param, _| {
                match param.kind {
                    ty::GenericParamDefKind::Type { .. } => {
                        // Smarter fallback: Substitute T -> [u8; CACHE_LINE_SIZE]
                        // This gives a safer, pessimistic offset estimate for large generic types
                        ty::Ty::new_array(cx.tcx, cx.tcx.types.u8, cache_line_size).into()
                    },
                    ty::GenericParamDefKind::Lifetime => cx.tcx.lifetimes.re_erased.into(),
                    ty::GenericParamDefKind::Const { .. } => cx.tcx.consts.true_.into(),
                }
            });

            let ty = cx.tcx.type_of(def_id).instantiate(cx.tcx, dummy_args);
            
            // Outer check: If the struct has an explicit unsafe impl Sync, NEVER filter it.
            let definitely_not_sync = if adt_has_sync_rescue(cx.tcx, def_id) {
                false
            } else if let rustc_middle::ty::Adt(def, args) = ty.kind() {
                def.all_fields().any(|f| field_is_definitely_not_sync(cx.tcx, f.ty(cx.tcx, args)))
            } else {
                false
            };

            if definitely_not_sync {
                return;
            }

            let layout = match cx.layout_of(ty) {
                Ok(layout) => layout,
                Err(_) => return, // Could not compute layout
            };

            let struct_align = layout.align.abi.bytes();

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

            use rustc_middle::ty::TypeVisitableExt;
            let mut primitives: Vec<(usize, String, u64, Span, bool)> = Vec::new();
            let mut all_fields: Vec<(usize, String, u64, Span, bool)> = Vec::new();
            let mut visited = std::collections::HashSet::new();

            for (idx, field_def) in variant_data.fields().iter().enumerate() {
                let field_ty_unsubst = cx.tcx.type_of(field_def.def_id).instantiate_identity();
                let depends_on_t = field_ty_unsubst.has_param();
                let field_ty = cx.tcx.type_of(field_def.def_id).instantiate(cx.tcx, dummy_args);
                let offset = layout.fields.offset(idx).bytes();
                
                if !field_ty.is_freeze(cx.tcx, rustc_middle::ty::TypingEnv::fully_monomorphized()) {
                    let inner_prims = get_primitives_recursive(
                        cx, field_ty, offset, field_def.ident.name.to_string(), field_def.span, depends_on_t, &mut visited, 1
                    );
                    for mut prim in inner_prims {
                        prim.0 = idx; // Preserve top-level index for GUARDED_DATA comparison
                        primitives.push(prim);
                    }
                }
                
                all_fields.push((idx, field_def.ident.name.to_string(), offset, field_def.span, depends_on_t));
                
                if let ty::Array(inner_ty, len_const) = field_ty.kind() {
                    if !inner_ty.is_freeze(cx.tcx, rustc_middle::ty::TypingEnv::fully_monomorphized()) {
                        if let Ok(inner_layout) = cx.layout_of(*inner_ty) {
                            let elem_size = inner_layout.size.bytes();
                            let len = len_const.try_to_target_usize(cx.tcx).unwrap_or(0);
                            
                            if len > 1 && elem_size < cache_line_size {
                                let (type_conf, align_conf) = get_confidence_msg(depends_on_t, false);
                                let msg = format!("{} {} Heuristic: Array field `{}` contains concurrent primitives of size {} bytes, which is less than cache line size {} bytes. Adjacent elements will false-share.", type_conf, align_conf, field_def.ident.name, elem_size, cache_line_size);
                                clippy_utils::diagnostics::span_lint_and_help(
                                    cx, LINEFAULT_ARRAY_SHARDING, field_def.span, msg, None, format!("Wrap the array's element type in a struct with `#[repr(align({}))]`", cache_line_size)
                                );
                            }
                        }
                    }
                }
            }

            let get_help_msg = |s_align: u64, c_size: u64| -> String {
                if s_align < c_size {
                    format!("Struct alignment is {}, which is less than cache line size {}. Offset spacing is not guaranteed unless the struct is aligned. Consider adding `#[repr(align({}))]` to the struct itself.\n      note: struct likely uses repr(Rust); field offsets are compiler-version-specific.\n      Add `#[repr(C)]` or `#[repr(align(N))]` for stable layout guarantees.", s_align, c_size, c_size)
                } else {
                    format!("Wrap this field's type in a struct with `#[repr(align({}))]`, or insert manual padding bytes before it", c_size)
                }
            };

            // 1. Sort fields by offset for span-based clustering
            let mut sorted_prims = primitives.iter().collect::<Vec<_>>();
            sorted_prims.sort_by_key(|p| p.2);

            let mut sorted_all = all_fields.iter().collect::<Vec<_>>();
            sorted_all.sort_by_key(|p| p.2);

            // Extract primitive top-level indices for quick lookup
            let prim_indices: std::collections::HashSet<usize> = primitives.iter().map(|p| p.0).collect();

            let is_aligned = struct_align >= cache_line_size;

            // 2. Check LINEFAULT (Primitive vs Primitive)
            let mut prim_clusters = Vec::new();
            if !sorted_prims.is_empty() {
                if is_aligned {
                    let mut buckets: std::collections::HashMap<u64, Vec<_>> = std::collections::HashMap::new();
                    for prim in sorted_prims.iter() {
                        let bucket = prim.2 / cache_line_size;
                        buckets.entry(bucket).or_default().push(*prim);
                    }
                    for (_, mut group) in buckets {
                        group.sort_by_key(|p| p.2);
                        prim_clusters.push(group);
                    }
                } else {
                    let mut current_cluster = vec![sorted_prims[0]];
                    let mut cluster_min_offset = sorted_prims[0].2;

                    for i in 1..sorted_prims.len() {
                        let prim = sorted_prims[i];
                        if prim.2 - cluster_min_offset < cache_line_size {
                            current_cluster.push(prim);
                        } else {
                            prim_clusters.push(current_cluster);
                            current_cluster = vec![prim];
                            cluster_min_offset = prim.2;
                        }
                    }
                    prim_clusters.push(current_cluster);
                }
            }

            for group in prim_clusters.iter() {
                if group.len() > 1 {
                    let mut names = Vec::new();
                    let mut offsets = Vec::new();
                    let mut has_depends_on_t = false;
                    let mut is_reordered = false;

                    for w in group.windows(2) {
                        if w[0].0 > w[1].0 {
                            is_reordered = true;
                        }
                    }

                    for prim in group.iter() {
                        names.push(format!("`{}`", prim.1));
                        offsets.push(prim.2.to_string());
                        if prim.4 {
                            has_depends_on_t = true;
                        }
                    }

                    let (type_conf, align_conf) = get_confidence_msg(has_depends_on_t, false);
                    let mut msg = format!("{} {} Heuristic: concurrent primitives {} are clustered (span < {} bytes, offsets {}). This is a structural heuristic and not a guaranteed false-sharing issue.", type_conf, align_conf, names.join(", "), cache_line_size, offsets.join(", "));
                    
                    if is_reordered {
                        msg.push_str("\n      note: repr(Rust) reordered fields from declaration order.");
                    }

                    clippy_utils::diagnostics::span_lint_and_help(
                        cx, LINEFAULT, item.span, msg, None, get_help_msg(struct_align, cache_line_size)
                    );
                }
            }

            // 3. Check LINEFAULT_GUARDED_DATA (Primitive vs Non-Primitive)
            let mut all_clusters = Vec::new();
            if !sorted_all.is_empty() {
                if is_aligned {
                    let mut buckets: std::collections::HashMap<u64, Vec<_>> = std::collections::HashMap::new();
                    for field in sorted_all.iter() {
                        let bucket = field.2 / cache_line_size;
                        buckets.entry(bucket).or_default().push(*field);
                    }
                    for (_, mut group) in buckets {
                        group.sort_by_key(|p| p.2);
                        all_clusters.push(group);
                    }
                } else {
                    let mut current_cluster = vec![sorted_all[0]];
                    let mut cluster_min_offset = sorted_all[0].2;

                    for i in 1..sorted_all.len() {
                        let field = sorted_all[i];
                        if field.2 - cluster_min_offset < cache_line_size {
                            current_cluster.push(field);
                        } else {
                            all_clusters.push(current_cluster);
                            current_cluster = vec![field];
                            cluster_min_offset = field.2;
                        }
                    }
                    all_clusters.push(current_cluster);
                }
            }

            for all_group in all_clusters.iter() {
                let mut prims_in_line = Vec::new();
                let mut non_prims_in_line = Vec::new();

                for field in all_group.iter() {
                    if prim_indices.contains(&field.0) {
                        prims_in_line.push(*field);
                    } else {
                        non_prims_in_line.push(*field);
                    }
                }

                if !prims_in_line.is_empty() && !non_prims_in_line.is_empty() {
                    let mut names = Vec::new();
                    let mut offsets = Vec::new();
                    let mut has_depends_on_t = false;
                    let mut is_reordered = false;

                    for w in all_group.windows(2) {
                        if w[0].0 > w[1].0 {
                            is_reordered = true;
                        }
                    }

                    for field in all_group.iter() {
                        let kind = if prim_indices.contains(&field.0) { "(lock)" } else { "(data)" };
                        names.push(format!("`{}` {}", field.1, kind));
                        offsets.push(field.2.to_string());
                        if field.4 {
                            has_depends_on_t = true;
                        }
                    }

                    let (type_conf, align_conf) = get_confidence_msg(has_depends_on_t, false);
                    let mut msg = format!("{} {} Heuristic: primitives and data fields {} share a cache line span (< {} bytes, offsets {}). This is the guarded_data variant.", type_conf, align_conf, names.join(", "), cache_line_size, offsets.join(", "));
                    
                    if is_reordered {
                        msg.push_str("\n      note: repr(Rust) reordered fields from declaration order.");
                    }

                    clippy_utils::diagnostics::span_lint_and_help(
                        cx, LINEFAULT_GUARDED_DATA, item.span, msg, None, get_help_msg(struct_align, cache_line_size)
                    );
                }
            }
        }
    }
}

#[test]
fn ui() {
    dylint_testing::ui_test(env!("CARGO_PKG_NAME"), "ui");
}
