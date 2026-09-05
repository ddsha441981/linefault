use rustc_lint::{LateContext, LateLintPass};
use rustc_session::{declare_lint, declare_lint_pass};
use rustc_hir::{Expr, ExprKind, QPath};
use clippy_utils::diagnostics::span_lint_and_then;
use serde::Deserialize;

/// Which CAS ordering slot is being checked.
/// v0.6.4 (F-B): success and failure are checked independently.
#[derive(Clone, Copy)]
enum CasOrderingKind {
    Simple,      // non-CAS ops: single ordering arg
    CasSuccess,  // CAS args[n-2]
    CasFailure,  // CAS args[n-1]
}

/// Evidence level backing an ordering-downgrade suggestion.
///
/// v0.5.0 (M1): purana pass har jagah hardcoded `"HIGH"` bolta tha — jabki neeche
/// wali analysis loose syntactic heuristics thi. Ye enum honesty enforce karta hai:
/// - `Proven`    — MIR/data-flow evidence (v0.5.0 Phase 1+ ke baad hi milega; abhi emit nahi hota)
/// - `Likely`    — strong syntactic signal (e.g. discarded RMW result)
/// - `Heuristic` — proximity/scope guess (mutex-scope, external-sync, plain load/store default)
///
/// v0.6.0 auto-fixer sirf `Proven`/`Likely` ko `MachineApplicable` banayega; `Heuristic`
/// hamesha review-only rahega.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Confidence {
    #[allow(dead_code)] // reserved: emitted only once MIR proof lands (Phase 1)
    Proven,
    Likely,
    Heuristic,
}

impl Confidence {
    fn label(self) -> &'static str {
        match self {
            Confidence::Proven => "PROVEN",
            Confidence::Likely => "LIKELY",
            Confidence::Heuristic => "HEURISTIC",
        }
    }

    /// M6 (v0.6.0 groundwork): how safely can `cargo fix` apply this suggestion?
    /// Only evidence-backed levels (`Proven`/`Likely`) are machine-applicable; `Heuristic`
    /// suggestions are review-only. The M2 barrier guard forces `Heuristic`, so seqlock/
    /// Dekker patterns can never be auto-downgraded.
    fn applicability(self) -> rustc_errors::Applicability {
        match self {
            Confidence::Proven | Confidence::Likely => rustc_errors::Applicability::MachineApplicable,
            Confidence::Heuristic => rustc_errors::Applicability::MaybeIncorrect,
        }
    }
}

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
                                                // M1/M2: fences ko downgrade karna inherently uncertain hai —
                                                // ek lone SeqCst fence aksar seqlock/Dekker protocol ka hissa hota hai.
                                                diag.note(format!("confidence: {} — a lone SeqCst fence may anchor a store-load protocol; verify nothing depends on its global ordering before weakening.", Confidence::Heuristic.label()));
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

        // M5: CAS (`compare_exchange`, `compare_exchange_weak`) ke DO ordering args hote hain:
        // `(current, new, success, failure)`. Baaki ops (`store`/`load`/`swap`/`fetch_*`) ka
        // ordering last arg hota hai. Yahan decide karte hain (a) ye target op hai kya, aur
        // (b) kaunsa arg SeqCst-check karna hai.
        let is_cas = matches!(method_name, "compare_exchange" | "compare_exchange_weak");
        let is_simple = matches!(method_name,
            "fetch_add" | "fetch_sub" | "fetch_or" | "fetch_and" |
            "fetch_xor" | "store" | "load" | "swap"
        );
        if !is_cas && !is_simple { return; }

        // v0.6.4 (F-B): build a list of ordering args to check. Simple ops have one;
        // CAS has two (success + failure). We loop and emit one warning per SeqCst arg.
        let ordering_checks: Vec<(&Expr<'_>, CasOrderingKind)> = if is_cas {
            let n = args.len();
            if n < 2 { return; }
            vec![(&args[n - 2], CasOrderingKind::CasSuccess), (&args[n - 1], CasOrderingKind::CasFailure)]
        } else {
            let Some(a) = args.last() else { return };
            vec![(a, CasOrderingKind::Simple)]
        };

        for (ordering_arg, cas_kind) in ordering_checks {
            let ExprKind::Path(QPath::Resolved(_, path)) = ordering_arg.kind else { continue };
            let rustc_hir::def::Res::Def(_, def_id) = path.res else { continue };

            if !cx.tcx.def_path_str(def_id).ends_with("SeqCst") { continue; }

            let is_ignored = matches!(parent, rustc_hir::Node::Stmt(stmt) if matches!(stmt.kind, rustc_hir::StmtKind::Semi(_)));
            // M3: guard ka live-range iss atomic ko cover karta hai? (sirf existence nahi)
            let mutex_live = mutex_guard_live_at(cx, expr.hir_id, expr.span);
            // M4: iss atomic pe happens-before edge ordered hai? (store-before-spawn / load-after-join)
            let sync_ordered = external_sync_orders(cx, expr.hir_id, method_name, expr.span);

            // M1/M3/M4: har branch (Confidence, reason) deta hai.
            // - mutex_live / sync_ordered ab `Likely` deserve karte hain kyunki hum evidence
            //   (live-range / happens-before ordering) establish karte hain, sirf proximity nahi.
            // - Jahan ordering establish NAHI hoti, wahan hum external-sync ka andha claim NAHI
            //   karte — default Heuristic branch pe gir jaate hain.
            let (code, advice, confidence, reason) = match cas_kind {
                CasOrderingKind::Simple => {
                    if is_ignored && method_name.starts_with("fetch_") {
                        (
                            "LF101",
                            format!("Result is discarded. This pure counter does not require synchronization. Use `Ordering::Relaxed` ({} on {}, ~{} cycles).", rel_inst, arch, rel_cyc),
                            Confidence::Likely,
                            "discarded RMW result — no thread reads and reacts to this value"
                        )
                    } else if mutex_live {
                        (
                            "LF100",
                            format!("A Mutex/RwLock guard is held across this atomic access. If this atomic is protected by that lock, `Ordering::Relaxed` is sufficient — the lock provides Acquire/Release ({} on {}, ~{} cycles).", rel_inst, arch, rel_cyc),
                            Confidence::Likely,
                            "a lock guard is live (its scope covers this access); lock boundaries already provide ordering"
                        )
                    } else if sync_ordered {
                        let (adv, why) = if method_name == "load" {
                            ("`Ordering::Acquire` is sufficient: this load is ordered after a join/recv, which already provides a happens-before edge", "load happens-after a join/recv synchronization point")
                        } else {
                            ("`Ordering::Release` is sufficient: this store is ordered before a spawn/send, which already provides a happens-before edge", "store happens-before a spawn/send synchronization point")
                        };
                        (
                            "LF100",
                            format!("{} ({} on {}, ~{} cycles).", adv, rel_inst, arch, rel_cyc),
                            Confidence::Likely,
                            why
                        )
                    } else {
                        let (base_advice, reason) = match method_name {
                            "store" => if is_aarch64 {
                                ("Ordering::Release sufficient for stores (~8 cycles `stlr` vs ~30 cycles `dmb ish`)", "cross-thread load might require SeqCst if globally synchronized")
                            } else {
                                ("Ordering::Release sufficient for stores on x86 TSO (free `mov` vs ~88 cycles `lock; mfence`)", "cross-thread load might require SeqCst if globally synchronized")
                            },
                            "load"  => if is_aarch64 {
                                ("Ordering::Acquire sufficient for loads (~8 cycles `ldar` vs ~30 cycles `dmb ish`)", "cross-thread store might require SeqCst if globally synchronized")
                            } else {
                                ("Ordering::Acquire sufficient for loads on x86 TSO (free `mov` vs ~88 cycles `lock; mfence`)", "cross-thread store might require SeqCst if globally synchronized")
                            },
                            _       => ("Ordering::AcqRel or Ordering::Relaxed may be sufficient", "verify no global ordering dependency"),
                        };
                        ("LF100", base_advice.to_string(), Confidence::Heuristic, reason)
                    }
                }
                CasOrderingKind::CasSuccess => {
                    // M5: CAS ki success ordering SeqCst hai. AcqRel aksar sufficient hota hai
                    // (success side pe Acquire+Release semantics). Kabhi Relaxed auto-suggest nahi
                    // karte — CAS aksar lock-free publish/claim protocol hota hai, isliye conservative.
                    (
                        "LF100",
                        format!("`{}` uses SeqCst for its success ordering. `Ordering::AcqRel` is usually sufficient unless a global total order across other atomics is required ({} on {}, ~{} cycles).", method_name, rel_inst, arch, rel_cyc),
                        Confidence::Heuristic,
                        "CAS success ordering — AcqRel typically suffices, but verify no cross-atomic total-order dependency"
                    )
                }
                CasOrderingKind::CasFailure => {
                    // v0.6.4 (F-B): failure ordering is the ordering of the *load* observed on CAS
                    // failure. Failure ordering can only be SeqCst/Acquire/Relaxed — never
                    // Release/AcqRel — so Acquire is usually sufficient.
                    (
                        "LF100",
                        format!("`{}` uses SeqCst for its failure ordering. `Ordering::Acquire` is usually sufficient — failure ordering is the load observed on CAS failure, which only needs Acquire semantics ({} on {}, ~{} cycles).", method_name, rel_inst, arch, rel_cyc),
                        Confidence::Heuristic,
                        "CAS failure ordering — Acquire typically suffices, failure can only be SeqCst/Acquire/Relaxed"
                    )
                }
            };

            // M2: store-load / fence ordering protocol (seqlock, Dekker, IRIW) is genuinely
            // SeqCst-dependent. Agar aisa pattern iss scope mein dikhe to downgrade khatarnaak hai —
            // confidence ko Heuristic pe cap karo aur explicit warning note lagao.
            let barrier_protocol = has_seqcst_barrier_protocol(cx, expr.hir_id);
            let confidence = if barrier_protocol { Confidence::Heuristic } else { confidence };

            let reduction = if seq_cyc > 0 && seq_cyc > rel_cyc {
                ((seq_cyc - rel_cyc) as f64 / seq_cyc as f64 * 100.0) as u32
            } else { 0 };

            // M6: concrete replacement ordering + exact token span.
            let suggested_ordering = match cas_kind {
                CasOrderingKind::Simple => {
                    if is_ignored && method_name.starts_with("fetch_") {
                        "Relaxed"
                    } else if mutex_live {
                        "Relaxed"
                    } else if sync_ordered {
                        if method_name == "load" { "Acquire" } else { "Release" }
                    } else {
                        match method_name {
                            "store" => "Release",
                            "load" => "Acquire",
                            _ => "Relaxed",
                        }
                    }
                }
                CasOrderingKind::CasSuccess => "AcqRel",
                CasOrderingKind::CasFailure => "Acquire",
            };
            let replacement = if path.segments.len() > 1 {
                let prefix: Vec<&str> = path.segments[..path.segments.len() - 1]
                    .iter()
                    .map(|s| s.ident.as_str())
                    .collect();
                format!("{}::{}", prefix.join("::"), suggested_ordering)
            } else {
                suggested_ordering.to_string()
            };
            let fix_span = ordering_arg.span;
            let fix_applicability = confidence.applicability();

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
                    if barrier_protocol {
                        diag.note("a store-load / SeqCst-fence ordering pattern (e.g. seqlock, Dekker, or IRIW) is present in this scope — SeqCst may be REQUIRED here. Do NOT downgrade without review.");
                    }
                    diag.note(format!("confidence: {} — {}", confidence.label(), reason));
                    diag.span_suggestion(
                        fix_span,
                        format!("replace with `Ordering::{}`", suggested_ordering),
                        replacement,
                        fix_applicability,
                    );
                }
            );
        }
    }
}

/// M3: Is a Mutex/RwLock guard *live* at this atomic access — i.e. does a guard binding's
/// scope actually cover the access?
///
/// The old `is_under_mutex_scope` returned true if *any* guard-typed binding existed in an
/// ancestor block, even one declared textually *after* the atomic (not yet locked) — that
/// over-claims. Here we additionally require the guard's `let` binding to appear **before**
/// the atomic in program order. Since a guard drops at the end of its block, a guard bound
/// earlier in the same or an enclosing block is provably still held at the access.
///
/// This does NOT prove the guard protects *this specific* atomic (that needs MIR alias
/// analysis — future work), so it earns `Likely`, not `Proven`.
fn mutex_guard_live_at(
    cx: &LateContext<'_>,
    start_hir_id: rustc_hir::HirId,
    atomic_span: rustc_span::Span,
) -> bool {
    fn is_guard_ty(ty_str: &str) -> bool {
        ty_str.contains("MutexGuard")
            || ty_str.contains("RwLockGuard")
            || ty_str.contains("RwLockReadGuard")
            || ty_str.contains("RwLockWriteGuard")
    }

    for (_, node) in cx.tcx.hir_parent_iter(start_hir_id) {
        if let rustc_hir::Node::Block(block) = node {
            for stmt in block.stmts {
                if let rustc_hir::StmtKind::Let(local) = stmt.kind {
                    // Guard binding must be established BEFORE the atomic access (program order).
                    if local.span.lo() >= atomic_span.lo() {
                        continue;
                    }
                    // Type of the bound pattern; falls back to the initializer's type.
                    let ty_opt = cx
                        .typeck_results()
                        .node_type_opt(local.pat.hir_id)
                        .or_else(|| local.init.and_then(|e| cx.typeck_results().expr_ty_opt(e)));
                    if let Some(ty) = ty_opt {
                        if is_guard_ty(&ty.to_string()) {
                            return true;
                        }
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

/// M4: Does an external synchronization point establish a happens-before edge that *orders*
/// this specific atomic access?
///
/// The old `has_external_synchronization` returned true if a `spawn`/`join`/`send`/`recv`
/// appeared *anywhere* in an ancestor block — even after the access, or unrelated to it.
/// That over-claims. Here we require a directional ordering in program order:
///   - a **store** is safe at `Release` if a `spawn`/`send` occurs **after** it
///     (the store is published to the spawned/receiving thread), and
///   - a **load** is safe at `Acquire` if a `join`/`recv` occurs **before** it
///     (the load observes what the joined/sending thread produced).
/// When no such ordering exists we return false (no blind downgrade).
///
/// Directional, not alias-proven, so it earns `Likely`, not `Proven`.
fn external_sync_orders(
    cx: &LateContext<'_>,
    start_hir_id: rustc_hir::HirId,
    method_name: &str,
    atomic_span: rustc_span::Span,
) -> bool {
    use rustc_hir::intravisit::{Visitor, walk_expr};

    // Which sync direction matters for this op?
    // store → needs a later publish (spawn/send); load → needs an earlier acquire (join/recv).
    let (want_before, want_after): (&[&str], &[&str]) = match method_name {
        "store" => (&[], &["spawn", "send"]),
        "load" => (&["join", "recv"], &[]),
        _ => return false, // swap/fetch_* : ambiguous direction, stay Heuristic
    };

    struct SyncVisitor<'a> {
        atomic_span: rustc_span::Span,
        want_before: &'a [&'a str],
        want_after: &'a [&'a str],
        found: bool,
    }
    impl<'a, 'tcx> Visitor<'tcx> for SyncVisitor<'a> {
        fn visit_expr(&mut self, ex: &'tcx rustc_hir::Expr<'tcx>) {
            let name = match ex.kind {
                rustc_hir::ExprKind::MethodCall(seg, ..) => Some(seg.ident.name),
                rustc_hir::ExprKind::Call(callee, _) => {
                    if let rustc_hir::ExprKind::Path(rustc_hir::QPath::Resolved(_, p)) = callee.kind {
                        p.segments.last().map(|s| s.ident.name)
                    } else {
                        None
                    }
                }
                _ => None,
            };
            if let Some(name) = name {
                let n = name.as_str();
                // sync BEFORE the atomic (its span ends before the access begins)
                if self.want_before.contains(&n) && ex.span.hi() <= self.atomic_span.lo() {
                    self.found = true;
                }
                // sync AFTER the atomic (its span begins after the access ends)
                if self.want_after.contains(&n) && ex.span.lo() >= self.atomic_span.hi() {
                    self.found = true;
                }
            }
            walk_expr(self, ex);
        }
    }

    // Walk the enclosing function body once.
    for (_, node) in cx.tcx.hir_parent_iter(start_hir_id) {
        let body_id = match node {
            rustc_hir::Node::Item(item) => {
                if let rustc_hir::ItemKind::Fn { body, .. } = item.kind { Some(body) } else { None }
            }
            rustc_hir::Node::ImplItem(ii) => {
                if let rustc_hir::ImplItemKind::Fn(_, body) = ii.kind { Some(body) } else { None }
            }
            rustc_hir::Node::TraitItem(ti) => {
                if let rustc_hir::TraitItemKind::Fn(_, rustc_hir::TraitFn::Provided(body)) = ti.kind {
                    Some(body)
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some(body_id) = body_id {
            let body = cx.tcx.hir_body(body_id);
            let mut v = SyncVisitor { atomic_span, want_before, want_after, found: false };
            walk_expr(&mut v, body.value);
            return v.found;
        }
        if matches!(node, rustc_hir::Node::Item(_)) {
            break;
        }
    }
    false
}

/// M2: Detects whether the enclosing function contains a store-load / SeqCst-fence
/// ordering *protocol* — the class of patterns (seqlock, Dekker/Peterson, IRIW) that
/// genuinely rely on SeqCst's single total order and MUST NOT be blindly downgraded.
///
/// Sound over-approximation: we prefer to *suppress* a downgrade (miss an optimization)
/// over suggesting an unsound one. We flag the scope if either:
///   (a) a `fence(SeqCst)` / `compiler_fence(SeqCst)` appears in it (protocol anchor), or
///   (b) there is at least one atomic `store` AND at least one atomic `load` on
///       *textually distinct* receivers (the store-buffering / Dekker shape — one thread
///       stores its flag then loads the other's).
/// A single atomic used only via load OR only via store (a plain counter) does not trip this.
fn has_seqcst_barrier_protocol(cx: &LateContext<'_>, start_hir_id: rustc_hir::HirId) -> bool {
    use rustc_hir::intravisit::{Visitor, walk_expr};

    struct ProtocolVisitor<'a, 'tcx> {
        cx: &'a LateContext<'tcx>,
        fence: bool,
        stores: Vec<String>,
        loads: Vec<String>,
    }
    impl<'a, 'tcx> ProtocolVisitor<'a, 'tcx> {
        fn recv_snippet(&self, recv: &rustc_hir::Expr<'_>) -> String {
            self.cx
                .tcx
                .sess
                .source_map()
                .span_to_snippet(recv.span)
                .unwrap_or_default()
        }
    }
    impl<'a, 'tcx> Visitor<'tcx> for ProtocolVisitor<'a, 'tcx> {
        fn visit_expr(&mut self, ex: &'tcx rustc_hir::Expr<'tcx>) {
            // (a) fence anchors
            if let ExprKind::Call(callee, _) = ex.kind {
                if let ExprKind::Path(ref qpath) = callee.kind {
                    if let Some(def_id) =
                        self.cx.typeck_results().qpath_res(qpath, callee.hir_id).opt_def_id()
                    {
                        let p = self.cx.tcx.def_path_str(def_id);
                        if p.ends_with("atomic::fence") || p.ends_with("atomic::compiler_fence") {
                            self.fence = true;
                        }
                    }
                }
            }
            // (b) atomic store / load receivers
            if let ExprKind::MethodCall(method, recv, _, _) = ex.kind {
                let name = method.ident.name.as_str();
                if name == "store" || name == "load" {
                    // Confirm the receiver is actually an atomic, not an unrelated `.load()`.
                    // Fetch typeck results per-owner so walking into a closure body (which has
                    // its own typeck table) never trips the wrong-owner assertion / panics.
                    let owner = recv.hir_id.owner.def_id;
                    let is_atomic = self
                        .cx
                        .tcx
                        .typeck(owner)
                        .expr_ty_adjusted(recv)
                        .to_string()
                        .contains("Atomic");
                    if is_atomic {
                        let snip = self.recv_snippet(recv);
                        if name == "store" {
                            self.stores.push(snip);
                        } else {
                            self.loads.push(snip);
                        }
                    }
                }
            }
            walk_expr(self, ex);
        }
    }

    // Find the enclosing body (function) and walk it once.
    for (_, node) in cx.tcx.hir_parent_iter(start_hir_id) {
        let body_id = match node {
            rustc_hir::Node::Item(item) => {
                if let rustc_hir::ItemKind::Fn { body, .. } = item.kind { Some(body) } else { None }
            }
            rustc_hir::Node::ImplItem(ii) => {
                if let rustc_hir::ImplItemKind::Fn(_, body) = ii.kind { Some(body) } else { None }
            }
            rustc_hir::Node::TraitItem(ti) => {
                if let rustc_hir::TraitItemKind::Fn(_, rustc_hir::TraitFn::Provided(body)) = ti.kind {
                    Some(body)
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some(body_id) = body_id {
            let body = cx.tcx.hir_body(body_id);
            let mut v = ProtocolVisitor { cx, fence: false, stores: Vec::new(), loads: Vec::new() };
            walk_expr(&mut v, body.value);
            if v.fence {
                return true;
            }
            // store-load on distinct receivers → Dekker/store-buffering shape.
            for s in &v.stores {
                if v.loads.iter().any(|l| l != s) {
                    return true;
                }
            }
            return false;
        }
        if matches!(node, rustc_hir::Node::Item(_)) {
            break;
        }
    }
    false
}

