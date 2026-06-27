use rustc_middle::ty::{self, Ty, TyCtxt};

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
