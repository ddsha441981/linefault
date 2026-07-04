#!/bin/bash
#
# LineFault — external-crate verification harness
#
# Counts lint hits across a fixed set of external crates and writes a report.
#
# NOTE on counting: lint *messages* can themselves mention other lint codes
# (e.g. an LF201 message says "LF200 requires an observed usage signal", and
# help/note lines repeat text). A naive `grep -c "LF200"` therefore over-counts.
# We only count the diagnostic HEADER line, which is anchored as:
#     warning: [LFxxx] ...
# so each finding is counted exactly once. cargo also re-lints per build target
# (lib/test/bench/example), which can emit the SAME finding more than once; we
# additionally report a de-duplicated count keyed on the struct name.

set -u

# ── Setup ───────────────────────────────────────────────────────────────────
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
LINEFAULT_DIR="$(dirname "$SCRIPT_DIR")"
PARENT_DIR="$(dirname "$LINEFAULT_DIR")"

export DYLINT_LIBRARY_PATH="$LINEFAULT_DIR/target/debug"

# Version comes from Cargo.toml, never hardcoded.
VERSION=$(grep -m1 '^version' "$LINEFAULT_DIR/Cargo.toml" | sed -E 's/.*"([^"]+)".*/\1/')
GITHASH=$(cd "$LINEFAULT_DIR" && git rev-parse --short HEAD 2>/dev/null)
BRANCH_LINE=$(cd "$LINEFAULT_DIR" && git log --oneline -1 2>/dev/null)

# Report filename carries version + commit so runs are self-identifying:
#   verification_v0.6.2_efe8c60.txt
# A stable `verification_latest.txt` symlink always points at the newest run.
RESULT="$SCRIPT_DIR/verification_v${VERSION}_${GITHASH}.txt"

CRATES="dashmap parking_lot crossbeam hashbrown pulse_map rayon tokio torture_test torture_tests warp"

# ── Rebuild linefault (abort on failure) ────────────────────────────────────
echo "Building linefault v$VERSION ..."
if ! ( cd "$LINEFAULT_DIR" && cargo build ); then
    echo "ERROR: cargo build failed — aborting verification." >&2
    exit 1
fi

# count_header <output> <code-regex>
#   counts anchored diagnostic headers only: `warning: [<code>] ...`
count_header() {
    grep -cE "^warning: \[($2)\]" <<< "$1"
}

# count_unique_structs <output> <code-regex>
#   de-dupes findings across build targets by the struct name in the message.
count_unique_structs() {
    grep -E "^warning: \[($2)\]" <<< "$1" \
        | grep -oP 'fields in `\K[^`]+' \
        | sort -u | wc -l
}

# ── Report header ───────────────────────────────────────────────────────────
{
    echo "═══════════════════════════════════════════════════════════════"
    echo "  LineFault v$VERSION — VERIFICATION RUN"
    echo "  Date: $(date '+%Y-%m-%d %H:%M:%S %Z')"
    echo "  Branch: $BRANCH_LINE"
    echo "═══════════════════════════════════════════════════════════════"
    echo ""
} > "$RESULT"

# ── Run tests ───────────────────────────────────────────────────────────────
cd "$PARENT_DIR/external_tests" || { echo "ERROR: external_tests missing" >&2; exit 1; }

for d in $CRATES; do
    if [[ ! -d "$d" ]]; then
        echo "  (skip: $d not found)" >> "$RESULT"
        continue
    fi

    {
        echo ""
        echo "┌─────────────────────────────────────────────"
        echo "│ TEST: $d"
        echo "└─────────────────────────────────────────────"
    } >> "$RESULT"

    cd "$d" || continue
    cargo clean 2>/dev/null

    # Torture suites use deny-lints, so a single run exits non-zero and cargo
    # short-circuits, making counts unstable. Split: run 1 for the exit code,
    # run 2 with --cap-lints warn for deterministic counts.
    if [[ "$d" == torture* ]]; then
        cargo dylint --lib linefault > /dev/null 2>&1
        EXIT=$?
        OUTPUT=$(RUSTFLAGS="--cap-lints warn" cargo dylint --lib linefault 2>&1)
    else
        OUTPUT=$(cargo dylint --lib linefault 2>&1)
        EXIT=$?
    fi

    WARNINGS=$(grep -cE "^warning: \[" <<< "$OUTPUT")
    PANICS=$(grep -cE "panicked|internal compiler error|ICE" <<< "$OUTPUT")

    LF200=$(count_header "$OUTPUT" "LF200")
    LF201=$(count_header "$OUTPUT" "LF201")
    LF204=$(count_header "$OUTPUT" "LF204")
    LF10X=$(count_header "$OUTPUT" "LF100|LF101|LF102")
    LF20X=$(count_header "$OUTPUT" "LF202|LF203")

    LF200_U=$(count_unique_structs "$OUTPUT" "LF200")
    LF201_U=$(count_unique_structs "$OUTPUT" "LF201")

    # Phase-4 estimate tags and nesting notes are body lines, not headers.
    PHASE4=$(grep -cE "EstimateCopyBound|EstimateSendSync|EstimateUnbounded" <<< "$OUTPUT")
    NESTING=$(grep -c "nesting depth" <<< "$OUTPUT")

    {
        echo "  Warnings (headers):   $WARNINGS"
        echo "  Panics/ICE:           $PANICS"
        echo "  LF200 hits:           $LF200   (unique structs: $LF200_U)"
        echo "  LF201 hits:           $LF201   (unique structs: $LF201_U)"
        echo "  LF204 hits:           $LF204"
        echo "  LF100/101/102 hits:   $LF10X"
        echo "  LF202/203 hits:       $LF20X"
        echo "  Phase4 generic tags:  $PHASE4"
        echo "  Nesting notes:        $NESTING"
        echo "  Exit code:            $EXIT"
    } >> "$RESULT"

    cd ..
done

{
    echo ""
    echo "═══════════════════════════════════════════════════════════════"
    echo "  VERIFICATION COMPLETE"
    echo "═══════════════════════════════════════════════════════════════"
} >> "$RESULT"

# Keep a stable pointer to the most recent run.
ln -sf "$(basename "$RESULT")" "$SCRIPT_DIR/verification_latest.txt"

echo ""
echo "Report written to: $RESULT"
echo "Latest pointer:    $SCRIPT_DIR/verification_latest.txt"
cat "$RESULT"
