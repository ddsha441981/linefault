#![feature(rustc_private)]
extern crate rustc_middle;

pub fn test(tcx: rustc_middle::ty::TyCtxt) {
    let a: Option<()> = tcx.const_param_default(rustc_span::def_id::DefId { krate: rustc_span::def_id::LOCAL_CRATE, index: rustc_span::def_id::DefIndex::from_u32(0) });
}
