use rustc_middle::ty::TyCtxt;
use rustc_hir::def_id::DefId;
fn test(tcx: TyCtxt<'_>, def_id: DefId) {
    let _ = tcx.visibility(def_id).is_public();
}
