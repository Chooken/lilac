#!/usr/bin/env bash
# Every test `cargo test --workspace` runs, in four groups at once that take about
# as long as each other: a third of the time. Logs go to target/test-logs.
#
#     bash scripts/test.sh
#
# A test file named in no group below runs in the last one, so none is left out. Those in
# `alone` run after all groups, with nothing beside them.
set -u
cd "$(dirname "$0")/.."

programs="run testing build shared_library"
heavy="fuzz bindgen math unicode references constants stays"
alone="sampling_alone"
logs=target/test-logs
mkdir -p "$logs"
rm -f "$logs"/*.log

cargo test --workspace --no-run --quiet || exit 1

# What the tests write goes beside the builds, not to the system drive. A run that
# was cut short leaves some, which the next one removes.
temp="$PWD/target/test-temp"
rm -rf "$temp"
mkdir -p "$temp"
if command -v cygpath > /dev/null; then
    temp=$(cygpath -m "$temp")
fi
export TMPDIR="$temp" TMP="$temp" TEMP="$temp"

others=""
for file in crates/lilac-cli/tests/*.rs; do
    name=$(basename "$file" .rs)
    case " $programs $heavy $alone " in
        *" $name "*) ;;
        *) others="$others $name" ;;
    esac
done

# The arguments that pick the named test files.
pick() {
    for name in "$@"; do
        printf -- '--test %s ' "$name"
    done
}

workers=()
group() {
    local log="$logs/$1.log"
    shift
    cargo test --no-fail-fast "$@" > "$log" 2>&1 &
    workers+=($!)
}

group crates --workspace --exclude lilac-cli
# shellcheck disable=SC2046,SC2086
group programs -p lilac-cli $(pick $programs)
# shellcheck disable=SC2046,SC2086
group heavy -p lilac-cli $(pick $heavy)
# shellcheck disable=SC2046,SC2086
group others -p lilac-cli --bins $(pick $others)

failed=0
for worker in "${workers[@]}"; do
    wait "$worker" || failed=1
done

# shellcheck disable=SC2046,SC2086
cargo test --no-fail-fast -p lilac-cli $(pick $alone) > "$logs/alone.log" 2>&1 || failed=1

grep -hE "^test .*FAILED|panicked at|^skipping|^error" "$logs"/*.log
echo "$(cat "$logs"/*.log | grep -c '^test result: ok') test files passed, $(cat "$logs"/*.log | grep -c '^test result: FAILED') failed (logs in $logs)"
if [ "$failed" = 1 ]; then
    echo "FAILED"
fi
exit "$failed"
