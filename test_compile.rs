use rustc_middle::ty::Ty;
fn test<'tcx>(ty: Ty<'tcx>) {
    let _ = clippy_utils::ty::implements_trait;
}
