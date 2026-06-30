#!/bin/bash

# Setup environment
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
LINEFAULT_DIR="$(dirname "$SCRIPT_DIR")"
PARENT_DIR="$(dirname "$LINEFAULT_DIR")"

cd "$PARENT_DIR"
export DYLINT_LIBRARY_PATH="$LINEFAULT_DIR/target/debug"
RESULT="$LINEFAULT_DIR/scripts/verification_final.txt"

# Rebuild linefault
cd "$LINEFAULT_DIR"
cargo build
cd "$PARENT_DIR/external_tests"

# Initialize report
echo "═══════════════════════════════════════════════════════════════" > $RESULT
echo "  LineFault v0.4.5 — VERIFICATION RUN" >> $RESULT
echo "  Date: $(date '+%Y-%m-%d %H:%M:%S %Z')" >> $RESULT
echo "  Branch: $(cd ../linefault && git log --oneline -1)" >> $RESULT
echo "═══════════════════════════════════════════════════════════════" >> $RESULT
echo "" >> $RESULT

# Run tests
#for d in dashmap parking_lot crossbeam hashbrown pulse_map rayon tokio torture_test torture_tests warp; do
for d in dashmap parking_lot crossbeam hashbrown pulse_map rayon tokio torture_test torture_tests warp; do 
    echo "" >> $RESULT
    echo "┌─────────────────────────────────────────────" >> $RESULT
    echo "│ TEST: $d" >> $RESULT
    echo "└─────────────────────────────────────────────" >> $RESULT
    
    cd "$d"
    cargo clean 2>/dev/null
    
    # Implement 2-Run Split for torture suites to ensure deny-lints fire but counts are stable
    if [[ "$d" == "torture"* ]]; then
        # Run 1: Strict mode for exit code
        cargo dylint --lib linefault > /dev/null 2>&1
        EXIT=$?
        
        # Run 2: Cap-lints mode for deterministic counts
        OUTPUT=$(RUSTFLAGS="--cap-lints warn" cargo dylint --lib linefault 2>&1)
    else
        # Single run for regular repos
        OUTPUT=$(cargo dylint --lib linefault 2>&1)
        EXIT=$?
    fi
    
    # Count occurrences
    WARNINGS=$(echo "$OUTPUT" | grep -c "^warning: \[")
    PANICS=$(echo "$OUTPUT" | grep -c "panicked\|ICE\|internal compiler error")
    LF200=$(echo "$OUTPUT" | grep -c "LF200")
    LF201=$(echo "$OUTPUT" | grep -c "LF201")
    LF204=$(echo "$OUTPUT" | grep -c "LF204")
    LF100=$(echo "$OUTPUT" | grep -c "LF100\|LF101\|LF102")
    LF202=$(echo "$OUTPUT" | grep -c "LF202\|LF203")
    PHASE4=$(echo "$OUTPUT" | grep -c "EstimateCopyBound\|EstimateSendSync\|EstimateUnbounded")
    NESTING=$(echo "$OUTPUT" | grep -c "nesting depth")
    
    # Write to report
    echo "  Warnings: $WARNINGS" >> $RESULT
    echo "  Panics/ICE: $PANICS" >> $RESULT
    echo "  LF200 hits: $LF200" >> $RESULT
    echo "  LF201 hits: $LF201" >> $RESULT
    echo "  LF204 hits: $LF204" >> $RESULT
    echo "  LF100/101/102 hits: $LF100" >> $RESULT
    echo "  LF202/203 hits: $LF202" >> $RESULT
    echo "  Phase4 generic tags: $PHASE4" >> $RESULT
    echo "  Nesting truncation notes: $NESTING" >> $RESULT
    echo "  Exit code: $EXIT" >> $RESULT
    
    cd ..
done

echo "" >> $RESULT
echo "═══════════════════════════════════════════════════════════════" >> $RESULT
echo "  VERIFICATION COMPLETE" >> $RESULT
echo "═══════════════════════════════════════════════════════════════" >> $RESULT

cat $RESULT
