#!/bin/bash
#
# LineFault — external-crate verification harness
# ------------------------------------------------
# Runs the LineFault dylint over a fixed panel of external crates and produces a
# self-identifying report (plain text + Markdown) with a per-crate breakdown, a
# summary table, and aggregate totals.
#
# COUNTING NOTE: lint *messages* can mention other lint codes (an LF201 message
# reads "…LF200 requires an observed usage signal…", and help/note lines repeat
# text). A naive `grep -c "LF200"` therefore over-counts. We count only the
# anchored diagnostic HEADER `^warning: [LFxxx]`, so each finding is counted
# once. cargo also re-lints per build target (lib/test/bench/example), emitting
# the same finding more than once; we additionally report a de-duplicated count
# keyed on the struct name.
#
# PASS/FAIL: a crate passes when it has zero panics/ICE AND its exit code matches
# expectation (torture suites use deny-lints and are expected to exit 1; all
# other crates are expected to exit 0).

set -u
set -o pipefail

# ── Setup ───────────────────────────────────────────────────────────────────
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
LINEFAULT_DIR="$(dirname "$SCRIPT_DIR")"
PARENT_DIR="$(dirname "$LINEFAULT_DIR")"

export DYLINT_LIBRARY_PATH="$LINEFAULT_DIR/target/debug"

# Version + commit identify the run (version from Cargo.toml, never hardcoded).
VERSION=$(grep -m1 '^version' "$LINEFAULT_DIR/Cargo.toml" | sed -E 's/.*"([^"]+)".*/\1/')
GITHASH=$(cd "$LINEFAULT_DIR" && git rev-parse --short HEAD 2>/dev/null)
BRANCH=$(cd "$LINEFAULT_DIR" && git rev-parse --abbrev-ref HEAD 2>/dev/null)
BRANCH_LINE=$(cd "$LINEFAULT_DIR" && git log --oneline -1 2>/dev/null)
GITHASH=${GITHASH:-unknown}; BRANCH=${BRANCH:-unknown}; BRANCH_LINE=${BRANCH_LINE:-unknown}
RUN_DATE=$(date '+%Y-%m-%d %H:%M:%S %Z')

RESULT="$SCRIPT_DIR/verification_v${VERSION}_${GITHASH}.txt"
RESULT_MD="$SCRIPT_DIR/verification_v${VERSION}_${GITHASH}.md"

CRATES="${CRATES:-dashmap parking_lot crossbeam hashbrown pulse_map rayon tokio torture_test torture_tests warp}"

# ── Colors (terminal only; reports stay plain) ──────────────────────────────
if [[ -t 1 ]]; then
    C_RESET=$'\033[0m'; C_BOLD=$'\033[1m'; C_DIM=$'\033[2m'
    C_GREEN=$'\033[32m'; C_RED=$'\033[31m'; C_YELLOW=$'\033[33m'; C_CYAN=$'\033[36m'
else
    C_RESET=; C_BOLD=; C_DIM=; C_GREEN=; C_RED=; C_YELLOW=; C_CYAN=
fi

# ── Rebuild linefault (abort on failure) ────────────────────────────────────
printf '%sBuilding linefault v%s …%s\n' "$C_CYAN" "$VERSION" "$C_RESET"
if ! ( cd "$LINEFAULT_DIR" && cargo build ); then
    printf '%sERROR: cargo build failed — aborting verification.%s\n' "$C_RED" "$C_RESET" >&2
    exit 1
fi

# count_header <output> <code-regex>  → anchored diagnostic headers only
count_header() { grep -cE "^warning: \[($2)\]" <<< "$1"; }

# GNU grep -P is required by count_unique_structs; without it counts read 0.
grep -qoP x <<< x 2>/dev/null || \
    printf 'WARNING: grep -P unsupported here — unique-struct counts will read 0.\n' >&2

# count_unique_structs <output> <code-regex>  → de-duped by struct name
count_unique_structs() {
    grep -E "^warning: \[($2)\]" <<< "$1" | grep -oP 'fields in `\K[^`]+' | sort -u | wc -l
}

# expected_exit <crate>  → torture suites deny-lint (1), everything else 0
expected_exit() { [[ "$1" == torture* ]] && echo 1 || echo 0; }

# ── Report headers ──────────────────────────────────────────────────────────
{
    echo "═══════════════════════════════════════════════════════════════════════════"
    echo "  LineFault v$VERSION — VERIFICATION RUN"
    echo "═══════════════════════════════════════════════════════════════════════════"
    echo "  Date   : $RUN_DATE"
    echo "  Branch : $BRANCH"
    echo "  Commit : $BRANCH_LINE"
    echo "═══════════════════════════════════════════════════════════════════════════"
} > "$RESULT"

{
    echo "# LineFault v$VERSION — Verification Report"
    echo
    echo "| Field | Value |"
    echo "|-------|-------|"
    echo "| Date | $RUN_DATE |"
    echo "| Branch | \`$BRANCH\` |"
    echo "| Commit | \`$BRANCH_LINE\` |"
    echo
    echo "## Per-crate detail"
    echo
} > "$RESULT_MD"

# ── Run panel ───────────────────────────────────────────────────────────────
cd "$PARENT_DIR/external_tests" || { echo "ERROR: external_tests missing" >&2; exit 1; }

# Parallel arrays collect the summary rows.
declare -a S_CRATE S_STATUS S_WARN S_PANIC S_LF200 S_LF201 S_LF204 S_LF10X S_LF20X S_PH4 S_EXIT S_SECS
T_WARN=0; T_PANIC=0; T_LF200=0; T_LF201=0; T_LF204=0; T_LF10X=0; T_LF20X=0; T_PH4=0
N_PASS=0; N_FAIL=0

printf '\n%s%-14s %-6s %6s %6s %6s %6s %6s %5s %5s%s\n' \
    "$C_BOLD" "CRATE" "STATUS" "WARN" "LF200" "LF201" "LF10x" "LF20x" "ICE" "EXIT" "$C_RESET"
printf '%s%s%s\n' "$C_DIM" "$(printf '─%.0s' {1..72})" "$C_RESET"

for d in $CRATES; do
    if [[ ! -d "$d" ]]; then
        printf '%s%-14s SKIP (not found)%s\n' "$C_YELLOW" "$d" "$C_RESET"
        continue
    fi

    cd "$d" || continue
    CRATE_SHA=$(git rev-parse --short HEAD 2>/dev/null); CRATE_SHA=${CRATE_SHA:-local}
    cargo clean 2>/dev/null

    START=$(date +%s)
    # Torture suites use deny-lints → single run exits non-zero and cargo
    # short-circuits, making counts unstable. Run 1 = exit code; run 2 with
    # --cap-lints warn = deterministic counts.
    if [[ "$d" == torture* ]]; then
        cargo dylint --lib linefault > /dev/null 2>&1
        EXIT=$?
        OUTPUT=$(RUSTFLAGS="--cap-lints warn" cargo dylint --lib linefault 2>&1)
    else
        OUTPUT=$(cargo dylint --lib linefault 2>&1)
        EXIT=$?
    fi
    SECS=$(( $(date +%s) - START ))

    WARNINGS=$(grep -cE "^warning: \[" <<< "$OUTPUT")
    PANICS=$(grep -cE "panicked|internal compiler error|ICE" <<< "$OUTPUT")
    LF200=$(count_header "$OUTPUT" "LF200")
    LF201=$(count_header "$OUTPUT" "LF201")
    LF204=$(count_header "$OUTPUT" "LF204")
    LF10X=$(count_header "$OUTPUT" "LF100|LF101|LF102")
    LF20X=$(count_header "$OUTPUT" "LF202|LF203")
    LF200_U=$(count_unique_structs "$OUTPUT" "LF200")
    LF201_U=$(count_unique_structs "$OUTPUT" "LF201")
    PHASE4=$(grep -cE "EstimateCopyBound|EstimateSendSync|EstimateUnbounded" <<< "$OUTPUT")
    NESTING=$(grep -c "nesting depth" <<< "$OUTPUT")

    # Pass/fail: no crashes and exit code as expected.
    EXP=$(expected_exit "$d")
    if [[ "$PANICS" -eq 0 && "$EXIT" -eq "$EXP" ]]; then
        STATUS="PASS"; SC="$C_GREEN"; N_PASS=$((N_PASS+1))
    else
        STATUS="FAIL"; SC="$C_RED"; N_FAIL=$((N_FAIL+1))
    fi

    # Live table row.
    printf '%-14s %s%-6s%s %6s %6s %6s %6s %6s %5s %5s\n' \
        "$d" "$SC" "$STATUS" "$C_RESET" "$WARNINGS" "$LF200" "$LF201" "$LF10X" "$LF20X" "$PANICS" "$EXIT"

    # Detailed text section.
    {
        echo
        echo "┌─────────────────────────────────────────────"
        echo "│ TEST: $d   [$STATUS]   (${SECS}s)"
        echo "└─────────────────────────────────────────────"
        printf '  %-22s %s\n' "Panel SHA:" "$CRATE_SHA"
        printf '  %-22s %s\n' "Warnings (headers):" "$WARNINGS"
        printf '  %-22s %s\n' "Panics/ICE:" "$PANICS"
        printf '  %-22s %s   (unique structs: %s)\n' "LF200 hits:" "$LF200" "$LF200_U"
        printf '  %-22s %s   (unique structs: %s)\n' "LF201 hits:" "$LF201" "$LF201_U"
        printf '  %-22s %s\n' "LF204 hits:" "$LF204"
        printf '  %-22s %s\n' "LF100/101/102 hits:" "$LF10X"
        printf '  %-22s %s\n' "LF202/203 hits:" "$LF20X"
        printf '  %-22s %s\n' "Phase4 generic tags:" "$PHASE4"
        printf '  %-22s %s\n' "Nesting notes:" "$NESTING"
        printf '  %-22s %s (expected %s)\n' "Exit code:" "$EXIT" "$EXP"
    } >> "$RESULT"

    # Same detail, Markdown flavour (F-D: the .md heading used to sit empty).
    {
        echo "### $d — $STATUS (${SECS}s, panel \`$CRATE_SHA\`)"
        echo
        echo "| Metric | Value |"
        echo "|--------|-------|"
        echo "| Warnings (headers) | $WARNINGS |"
        echo "| Panics/ICE | $PANICS |"
        echo "| LF200 hits | $LF200 (unique structs: $LF200_U) |"
        echo "| LF201 hits | $LF201 (unique structs: $LF201_U) |"
        echo "| LF204 hits | $LF204 |"
        echo "| LF100/101/102 hits | $LF10X |"
        echo "| LF202/203 hits | $LF20X |"
        echo "| Phase4 generic tags | $PHASE4 |"
        echo "| Nesting notes | $NESTING |"
        echo "| Exit code | $EXIT (expected $EXP) |"
        echo
    } >> "$RESULT_MD"

    # Collect for summary + totals.
    S_CRATE+=("$d"); S_STATUS+=("$STATUS"); S_WARN+=("$WARNINGS"); S_PANIC+=("$PANICS")
    S_LF200+=("$LF200"); S_LF201+=("$LF201"); S_LF204+=("$LF204"); S_LF10X+=("$LF10X")
    S_LF20X+=("$LF20X"); S_PH4+=("$PHASE4"); S_EXIT+=("$EXIT"); S_SECS+=("$SECS")
    T_WARN=$((T_WARN+WARNINGS)); T_PANIC=$((T_PANIC+PANICS)); T_LF200=$((T_LF200+LF200))
    T_LF201=$((T_LF201+LF201)); T_LF204=$((T_LF204+LF204)); T_LF10X=$((T_LF10X+LF10X))
    T_LF20X=$((T_LF20X+LF20X)); T_PH4=$((T_PH4+PHASE4))

    cd ..
done

# ── Summary table (text report) ─────────────────────────────────────────────
{
    echo
    echo "═══════════════════════════════════════════════════════════════════════════"
    echo "  SUMMARY"
    echo "═══════════════════════════════════════════════════════════════════════════"
    printf '  %-14s %-6s %6s %6s %6s %6s %6s %5s %5s %5s\n' \
        "CRATE" "STATUS" "WARN" "LF200" "LF201" "LF10x" "LF20x" "PH4" "ICE" "EXIT"
    printf '  %s\n' "$(printf '─%.0s' {1..74})"
    for i in "${!S_CRATE[@]}"; do
        printf '  %-14s %-6s %6s %6s %6s %6s %6s %5s %5s %5s\n' \
            "${S_CRATE[$i]}" "${S_STATUS[$i]}" "${S_WARN[$i]}" "${S_LF200[$i]}" "${S_LF201[$i]}" \
            "${S_LF10X[$i]}" "${S_LF20X[$i]}" "${S_PH4[$i]}" "${S_PANIC[$i]}" "${S_EXIT[$i]}"
    done
    printf '  %s\n' "$(printf '─%.0s' {1..74})"
    printf '  %-14s %-6s %6s %6s %6s %6s %6s %5s %5s %5s\n' \
        "TOTAL" "${N_PASS}/${#S_CRATE[@]}" "$T_WARN" "$T_LF200" "$T_LF201" "$T_LF10X" "$T_LF20X" "$T_PH4" "$T_PANIC" "-"
    echo
    if [[ "$N_FAIL" -eq 0 ]]; then
        echo "  RESULT: ALL $N_PASS CRATES PASSED — 0 panics/ICE."
    else
        echo "  RESULT: $N_FAIL FAILED, $N_PASS passed."
    fi
    echo "═══════════════════════════════════════════════════════════════════════════"
} >> "$RESULT"

# ── Summary table (Markdown report) ─────────────────────────────────────────
{
    echo
    echo "## Summary"
    echo
    echo "| Crate | Status | Warn | LF200 | LF201 | LF10x | LF20x | PH4 | ICE | Exit |"
    echo "|-------|:------:|-----:|------:|------:|------:|------:|----:|----:|-----:|"
    for i in "${!S_CRATE[@]}"; do
        printf '| %s | %s | %s | %s | %s | %s | %s | %s | %s | %s |\n' \
            "${S_CRATE[$i]}" "${S_STATUS[$i]}" "${S_WARN[$i]}" "${S_LF200[$i]}" "${S_LF201[$i]}" \
            "${S_LF10X[$i]}" "${S_LF20X[$i]}" "${S_PH4[$i]}" "${S_PANIC[$i]}" "${S_EXIT[$i]}"
    done
    printf '| **TOTAL** | **%s/%s** | **%s** | **%s** | **%s** | **%s** | **%s** | **%s** | **%s** | — |\n' \
        "$N_PASS" "${#S_CRATE[@]}" "$T_WARN" "$T_LF200" "$T_LF201" "$T_LF10X" "$T_LF20X" "$T_PH4" "$T_PANIC"
    echo
    if [[ "$N_FAIL" -eq 0 ]]; then
        echo "**Result:** ✅ all $N_PASS crates passed — 0 panics/ICE."
    else
        echo "**Result:** ❌ $N_FAIL failed, $N_PASS passed."
    fi
} >> "$RESULT_MD"

# Stable pointers to the most recent run.
ln -sf "$(basename "$RESULT")"    "$SCRIPT_DIR/verification_latest.txt"
ln -sf "$(basename "$RESULT_MD")" "$SCRIPT_DIR/verification_latest.md"

# ── Console footer ──────────────────────────────────────────────────────────
printf '%s%s%s\n' "$C_DIM" "$(printf '─%.0s' {1..72})" "$C_RESET"
if [[ "$N_FAIL" -eq 0 ]]; then
    printf '%s%sRESULT: ALL %s CRATES PASSED — 0 panics/ICE.%s\n' "$C_BOLD" "$C_GREEN" "$N_PASS" "$C_RESET"
else
    printf '%s%sRESULT: %s FAILED, %s passed.%s\n' "$C_BOLD" "$C_RED" "$N_FAIL" "$N_PASS" "$C_RESET"
fi
echo
echo "Text report : $RESULT"
echo "Markdown    : $RESULT_MD"
echo "Latest      : $SCRIPT_DIR/verification_latest.{txt,md}"
