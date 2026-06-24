use rustc_lint::{LateContext, LateLintPass};
use rustc_session::{declare_lint, declare_lint_pass};
use rustc_hir::{ExprKind, QPath};
use clippy_utils::diagnostics::span_lint_and_then;
use serde::Deserialize;

#[derive(Deserialize, Clone)]
struct ArchLatency {
    seqcst_cycles: u32,
    relaxed_cycles: u32,
}

#[derive(Deserialize, Default)]
struct LatencyConfig {
    x86_64: Option<ArchLatency>,
    aarch64: Option<ArchLatency>,
}

fn get_latency_config() -> &'static LatencyConfig {
    static CONFIG: std::sync::OnceLock<LatencyConfig> = std::sync::OnceLock::new();
    CONFIG.get_or_init(|| {
        if let Ok(home) = std::env::var("HOME") {
            let path = std::path::PathBuf::from(home).join(".linefault").join("latency.toml");
            if let Ok(content) = std::fs::read_to_string(&path) {
                if let Ok(config) = toml::from_str::<LatencyConfig>(&content) {
                    return config;
                }
            }
        }
        LatencyConfig::default()
    })
}

fn get_arch_latency(arch: &str) -> ArchLatency {
    let config = get_latency_config();
    match arch {
        "aarch64" => config.aarch64.clone().unwrap_or(ArchLatency {
            seqcst_cycles: 30,
            relaxed_cycles: 4,
        }),
        _ => config.x86_64.clone().unwrap_or(ArchLatency {
            seqcst_cycles: 88,
            relaxed_cycles: 0,
        })
    }
}

declare_lint! {
    /// **What it does:** Detects the use of `Ordering::SeqCst` where a weaker ordering
    /// (like `Release`, `Acquire`, or `Relaxed`) would be sufficient.
    ///
    /// **Why is this bad?** `SeqCst` emits heavy memory barriers (e.g., `lock; mfence` on x86)
    /// which can cost up to ~88 cycles. Weaker orderings like `Release`/`Acquire` cost
    /// ~4 cycles or are completely free on x86 TSO architectures.
    pub LINEFAULT_MEMORY_ORDERING,
    Warn,
    "detects SeqCst atomic ordering stronger than required"
}

declare_lint_pass!(MemoryOrdering => [LINEFAULT_MEMORY_ORDERING]);

impl<'tcx> LateLintPass<'tcx> for MemoryOrdering {
    fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx rustc_hir::Expr<'tcx>) {
        // Skip if inside a user-provided unsafe block, as the developer likely knows what they're doing
        let parent = cx.tcx.parent_hir_node(expr.hir_id);
        if matches!(parent, rustc_hir::Node::Block(b) if b.rules == rustc_hir::BlockCheckMode::UnsafeBlock(rustc_hir::UnsafeSource::UserProvided)) {
            return;
        }

        let arch = cx.tcx.sess.target.arch.to_string();
        let is_aarch64 = arch == "aarch64";
        let latency = get_arch_latency(&arch);
        
        let (seq_inst, seq_cyc) = if is_aarch64 { ("dmb ish", latency.seqcst_cycles) } else { ("mfence", latency.seqcst_cycles) };
        let (rel_inst, rel_cyc) = if is_aarch64 { ("ldr/str", latency.relaxed_cycles) } else { ("mov", latency.relaxed_cycles) };

        // Handle explicit fences: std::sync::atomic::fence(Ordering::SeqCst)
        if let ExprKind::Call(callee, args) = expr.kind {
            if let ExprKind::Path(ref qpath) = callee.kind {
                if let Some(def_id) = cx.typeck_results().qpath_res(qpath, callee.hir_id).opt_def_id() {
                    let path_str = cx.tcx.def_path_str(def_id);
                    if path_str == "core::sync::atomic::fence" || path_str == "std::sync::atomic::fence" ||
                       path_str == "core::sync::atomic::compiler_fence" || path_str == "std::sync::atomic::compiler_fence" {
                        if let Some(ordering_arg) = args.first() {
                            if let ExprKind::Path(QPath::Resolved(_, path)) = ordering_arg.kind {
                                if let rustc_hir::def::Res::Def(_, ordering_def_id) = path.res {
                                    if cx.tcx.def_path_str(ordering_def_id).ends_with("SeqCst") {
                                        let fn_name = if path_str.contains("compiler_fence") { "compiler_fence" } else { "fence" };
                                        
                                        let reduction = if seq_cyc > 0 && seq_cyc > rel_cyc {
                                            ((seq_cyc - rel_cyc) as f64 / seq_cyc as f64 * 100.0) as u32
                                        } else { 0 };

                                        span_lint_and_then(
                                            cx,
                                            LINEFAULT_MEMORY_ORDERING,
                                            expr.span,
                                            format!("[LF102] `{}` uses SeqCst ({}, ~{} cycles) — stronger than required.", fn_name, seq_inst, seq_cyc),
                                            |diag| {
                                                diag.help("A SeqCst fence emits a heavy global memory barrier. Consider if Acquire/Release fences are sufficient.");
                                                if reduction > 0 {
                                                    diag.note(format!("estimated gain: ~{}% reduction in barrier overhead", reduction));
                                                }
                                                diag.note("confidence: HIGH — explicit global fences are often unnecessary and bottleneck performance.");
                                            }
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
            return; // It was a function call, so we don't process it as a method call
        }

        let ExprKind::MethodCall(method, _recv, args, _) = expr.kind else { return };

        let method_name = method.ident.name.as_str();

        // CAS operations (compare_exchange) have subtle success/failure orderings, so we skip them for now
        let is_target = matches!(method_name,
            "fetch_add" | "fetch_sub" | "fetch_or" | "fetch_and" |
            "fetch_xor" | "store" | "load" | "swap"
        );
        if !is_target { return; }

        // The ordering is typically the last argument
        let Some(ordering_arg) = args.last() else { return };

        let ExprKind::Path(QPath::Resolved(_, path)) = ordering_arg.kind else { return };
        let rustc_hir::def::Res::Def(_, def_id) = path.res else { return };

        if !cx.tcx.def_path_str(def_id).ends_with("SeqCst") { return; }

        let is_ignored = matches!(parent, rustc_hir::Node::Stmt(stmt) if matches!(stmt.kind, rustc_hir::StmtKind::Semi(_)));
        let under_mutex = is_under_mutex_scope(cx, expr.hir_id);
        let has_sync = has_external_synchronization(cx, expr.hir_id);

        let (code, advice, confidence) = if is_ignored && method_name.starts_with("fetch_") {
            (
                "LF101",
                format!("Result is discarded. This pure counter does not require synchronization. Use `Ordering::Relaxed` ({} on {}, ~{} cycles).", rel_inst, arch, rel_cyc),
                "HIGH — no thread reads and reacts to this value"
            )
        } else if under_mutex {
            (
                "LF100",
                format!("Operation is under a Mutex/RwLock scope. `Ordering::Relaxed` is typically sufficient because the lock guarantees synchronization ({} on {}, ~{} cycles).", rel_inst, arch, rel_cyc),
                "HIGH — mutex lock/unlock already provides Acquire/Release barriers"
            )
        } else if has_sync {
            (
                "LF100",
                format!("Operation is bracketed by external synchronization (spawn/join/channel). `Ordering::Release` or `Acquire` is sufficient because the synchronization provides happens-before ordering ({} on {}, ~{} cycles).", rel_inst, arch, rel_cyc),
                "HIGH — external synchronization handles global ordering"
            )
        } else {
            let (base_advice, conf) = match method_name {
                "store" => if is_aarch64 {
                    ("Ordering::Release sufficient for stores (~8 cycles `stlr` vs ~30 cycles `dmb ish`)", "MEDIUM — cross-thread load might require SeqCst if globally synchronized")
                } else {
                    ("Ordering::Release sufficient for stores on x86 TSO (free `mov` vs ~88 cycles `lock; mfence`)", "MEDIUM — cross-thread load might require SeqCst if globally synchronized")
                },
                "load"  => if is_aarch64 {
                    ("Ordering::Acquire sufficient for loads (~8 cycles `ldar` vs ~30 cycles `dmb ish`)", "MEDIUM — cross-thread store might require SeqCst if globally synchronized")
                } else {
                    ("Ordering::Acquire sufficient for loads on x86 TSO (free `mov` vs ~88 cycles `lock; mfence`)", "MEDIUM — cross-thread store might require SeqCst if globally synchronized")
                },
                _       => ("Ordering::AcqRel or Ordering::Relaxed may be sufficient", "MEDIUM — verify no global ordering dependency"),
            };
            ("LF100", base_advice.to_string(), conf)
        };

        let reduction = if seq_cyc > 0 && seq_cyc > rel_cyc {
            ((seq_cyc - rel_cyc) as f64 / seq_cyc as f64 * 100.0) as u32
        } else { 0 };

        span_lint_and_then(
            cx,
            LINEFAULT_MEMORY_ORDERING,
            expr.span,
            format!("[{}] `{}` uses SeqCst ({}, ~{} cycles) — stronger than required.", code, method_name, seq_inst, seq_cyc),
            |diag| {
                diag.help(advice);
                if reduction > 0 {
                    diag.note(format!("estimated gain: ~{}% reduction in barrier overhead on this operation", reduction));
                }
                diag.note(format!("confidence: {}", confidence));
            }
        );
    }
}

fn is_under_mutex_scope(cx: &LateContext<'_>, start_hir_id: rustc_hir::HirId) -> bool {    for (_, node) in cx.tcx.hir_parent_iter(start_hir_id) {
        if let rustc_hir::Node::Block(block) = node {
            for stmt in block.stmts {
                if let Some(ty) = cx.typeck_results().node_type_opt(stmt.hir_id) {
                    let ty_str = ty.to_string();
                    if ty_str.contains("MutexGuard") || ty_str.contains("RwLockGuard") || ty_str.contains("RwLockReadGuard") || ty_str.contains("RwLockWriteGuard") {
                        return true;
                    }
                }
            }
        }
        if let rustc_hir::Node::Item(_) = node {
            break;
        }
    }
    false
}

fn has_external_synchronization(cx: &LateContext<'_>, start_hir_id: rustc_hir::HirId) -> bool {
    use rustc_hir::intravisit::{Visitor, walk_expr, walk_stmt};
    
    struct SyncVisitor { found: bool }
    impl<'tcx> Visitor<'tcx> for SyncVisitor {
        fn visit_expr(&mut self, ex: &'tcx rustc_hir::Expr<'tcx>) {
            if let rustc_hir::ExprKind::MethodCall(path, ..) = ex.kind {
                let name = path.ident.as_str();
                if name == "spawn" || name == "join" || name == "send" || name == "recv" {
                    self.found = true;
                }
            }
            if let rustc_hir::ExprKind::Call(callee, _) = ex.kind {
                if let rustc_hir::ExprKind::Path(rustc_hir::QPath::Resolved(_, path)) = callee.kind {
                    if let Some(seg) = path.segments.last() {
                        if seg.ident.as_str() == "spawn" {
                            self.found = true;
                        }
                    }
                }
            }
            walk_expr(self, ex);
        }
    }

    for (_, node) in cx.tcx.hir_parent_iter(start_hir_id) {
        if let rustc_hir::Node::Block(block) = node {
            for stmt in block.stmts {
                let mut v = SyncVisitor { found: false };
                walk_stmt(&mut v, stmt);
                if v.found {
                    return true;
                }
            }
        }
        if let rustc_hir::Node::Item(_) = node {
            break;
        }
    }
    false
}
