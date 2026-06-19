use rustc_middle::ty::{self, TyCtxt, Ty};
use rustc_hir::def_id::DefId;

fn adt_has_sync_rescue(tcx: TyCtxt<'_>, adt_def_id: DefId) -> bool {
    let Some(sync_trait) = tcx.lang_items().sync_trait() else {
        return false;
    };

    tcx.all_impls(sync_trait).any(|impl_def_id| {
        matches!(
            tcx.type_of(impl_def_id).skip_binder().kind(),
            ty::Adt(def, _) if def.did() == adt_def_id
        )
    })
}
