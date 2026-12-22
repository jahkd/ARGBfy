#!/usr/bin/env bash
set -uo pipefail

# Run the CI gates on this computer before a push.
#
# Usage: scripts/check.sh [--quick | --full]
#
#   (default)  Format, Clippy, tests, release build, text, scripts, workflows, and dependencies.
#   --quick    Format, Clippy, tests, and text only.
#   --full     The default gates, CodeQL, and Clippy for Windows and armv7 in Docker.
#
# Run --full before a release tag. A missing tool is a failure, not a skip.
# Set CODEQL to use a CodeQL CLI that is not on PATH.

cd "$(dirname "$0")/.." || exit 1

MODE="default"
case "${1:-}" in
  "") ;;
  --quick) MODE="quick" ;;
  --full) MODE="full" ;;
  -h|--help) sed -n '4,13s/^# \{0,1\}//p' "$0"; exit 0 ;;
  *) echo "Unknown option: $1" >&2; exit 2 ;;
esac

WORK="$(mktemp -d)"
trap 'rm -rf "${WORK}"' EXIT

# Run one gate. Print its log only when it fails.
gate() {
  local name="$1"; shift
  local start=${SECONDS} log
  log="$(mktemp "${WORK}/log.XXXXXX")"
  if "$@" >"${log}" 2>&1; then
    printf 'ok    %-32s %ss\n' "${name}" "$((SECONDS - start))"
  else
    {
      printf 'FAIL  %-32s %ss\n' "${name}" "$((SECONDS - start))"
      tail -n 60 "${log}" | sed 's/^/      /'
    } >"${log}.out"
    cat "${log}.out"
    echo "${name}" >>"${WORK}/failed"
  fi
}

ste_lint() {
  local file status=0
  while IFS= read -r file; do
    python3 -I scripts/ste-lint.py --disable synonym-rotation "${file}" || status=1
  done < <(git ls-files --cached --others --exclude-standard '*.md')
  return "${status}"
}

shell_lint() {
  git ls-files -z --cached --others --exclude-standard '*.sh' | xargs -0 shellcheck
}

audit_dependencies() {
  PATH="${PATH}:${HOME}/.cargo/bin" cargo audit
}

# Copy only the source files for CodeQL. The target folder makes the scan slow.
copy_sources() {
  mkdir -p "${WORK}/src"
  git ls-files -z --cached --others --exclude-standard \
    | tar --null --ignore-failed-read -T - -cf - | tar -xf - -C "${WORK}/src"
}

# Use the same query suites as the GitHub CodeQL default setup.
codeql_scan() {
  local language="$1" codeql="${CODEQL:-codeql}"
  "${codeql}" database create "${WORK}/db-${language}" --language="${language}" \
    --build-mode=none --source-root="${WORK}/src" --threads=0 || return 1
  "${codeql}" database analyze "${WORK}/db-${language}" \
    "codeql/${language}-queries:codeql-suites/${language}-code-scanning.qls" \
    --format=sarif-latest --output="${WORK}/${language}.sarif" --threads=0 || return 1
  python3 -I - "${WORK}/${language}.sarif" <<'PYEND'
import json, sys

# Reviewed false positives: (rule, file). The STE linter reads Markdown. It does not sanitize HTML.
ACCEPTED = {("py/bad-tag-filter", "scripts/ste-lint.py")}
found = []
for run in json.load(open(sys.argv[1], encoding="utf-8"))["runs"]:
    for result in run["results"]:
        place = result["locations"][0]["physicalLocation"]
        path = place["artifactLocation"]["uri"]
        if (result["ruleId"], path) not in ACCEPTED:
            line = place.get("region", {}).get("startLine", 0)
            found.append(f"{path}:{line}: {result['ruleId']}: {result['message']['text']}")
print("\n".join(found))
sys.exit(1 if found else 0)
PYEND
}

# Clippy with the newest stable Rust, for the host and for targets that need other libraries.
cross_clippy() {
  docker run --rm -v "${PWD}:/src:ro" -v argbfy-check-target:/target \
    -v argbfy-check-registry:/usr/local/cargo/registry argbfy-check "$1"
}

cargo_gates() {
  gate "clippy" cargo clippy --locked --workspace --all-targets -- -D warnings
  gate "tests" cargo test --locked --workspace
  if [ "${MODE}" != "quick" ]; then
    gate "release build" cargo build --locked --release --workspace
  fi
}

codeql_gates() {
  local language
  copy_sources || return
  for language in rust python actions; do
    gate "codeql ${language}" codeql_scan "${language}"
  done
}

cross_gates() {
  local target
  gate "check container" docker build -q -t argbfy-check -f scripts/check.Dockerfile scripts
  for target in x86_64-unknown-linux-gnu x86_64-pc-windows-gnu i686-pc-windows-gnu armv7-unknown-linux-gnueabihf; do
    gate "clippy ${target}" cross_clippy "${target}"
  done
}

# The groups do not depend on each other, so they run at the same time.
gate "format" cargo fmt --all -- --check
cargo_gates &
gate "text (STE)" ste_lint &
if [ "${MODE}" != "quick" ]; then
  gate "shellcheck" shell_lint &
  gate "actionlint" actionlint &
  gate "zizmor" zizmor --offline --min-severity medium .github/workflows &
  gate "cargo audit" audit_dependencies &
fi
if [ "${MODE}" = "full" ]; then
  codeql_gates &
  cross_gates &
fi
wait

if [ -s "${WORK}/failed" ]; then
  printf '\nFailed gates:\n'
  sed 's/^/  /' "${WORK}/failed"
  exit 1
fi
printf '\nAll gates passed.\n'
