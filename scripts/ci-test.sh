#!/bin/bash
# Runs the tests on GitHub and puts every failure into an annotation, which
# can be read without opening the log. Arguments choose the packages.
set -uo pipefail
cd "$(dirname "$0")/.."
log=$(mktemp)
cargo +stable test --locked --no-fail-fast "$@" 2>&1 | tee "$log"
result=${PIPESTATUS[0]}
if [[ $result != 0 ]]; then
    # The panic and what follows it, one annotation for each test.
    awk '/^---- .* stdout ----$/ { if (text) print text; text = $2; lines = 0; next }
         /^(failures:|test result:)/ { if (text) print text; text = ""; next }
         text && NF && lines < 12 { gsub(/%/, "%25"); text = text "%0A" $0; lines++ }' "$log" |
        head -9 | cut -c1-1500 | sed 's/^/::error title=Failed test::/'
    grep -E '^error' "$log" | sort -u | head -1 | sed 's/^/::error title=Tests::/'
fi
exit "$result"
