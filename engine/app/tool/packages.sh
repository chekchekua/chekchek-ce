#!/usr/bin/env bash
# The packages of the client: the members of the pub workspace (pubspec.yaml of the root) — the
# shell engine/app, a package per module (modules/<code>/client), the composition edition/client.
#
#   packages.sh list                   the folders of the members, from the root of the workspace
#   packages.sh sources                what `dart format` covers: the code of the members
#   packages.sh test [ARG…] [PATH…]    the tests: of every package that has any, or only the named
#                                      files and folders, each group in its own package
#   packages.sh test-modules [ARG…]    the tests of the module packages only
#   packages.sh test-shell [ARG…]      the tests of the shell and of the composition only
#
# PATH is from the root of the workspace (modules/vat/client/test/features/vat/vat_models_test.dart); `test/…` is a file of
# the shell. FLUTTER_TEST is the command of the tests (default: flutter test). The packages run one
# after another, none is skipped after a failure; the exit code says whether any failed.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
shell=engine/app
# a command line, with the quotes of the shell
eval "flutter_test=(${FLUTTER_TEST:-flutter test})"

members() {
  sed -n '/^workspace:/,/^[^ #-]/s/^ *- *//p' "$root/pubspec.yaml"
}

# the tests of one package: its folder, then the arguments
run_package() {
  local dir="$1"
  shift
  echo "==> $dir"
  (cd "$root/$dir" && "${flutter_test[@]}" --no-pub "$@")
}

test_packages() {
  local which="$1" m p owner failed=() args=() paths=()
  shift
  while (($#)); do
    case "$1" in
      -j | -r | -n | -N | -t | -x | --concurrency | --reporter | --name | --plain-name | --tags | --exclude-tags)
        args+=("$1" "${2-}")
        shift
        ;;
      -*) args+=("$1") ;;
      test | test/*) paths+=("$shell/$1") ;;
      *) paths+=("${1#./}") ;;
    esac
    shift
  done
  local packages
  mapfile -t packages < <(members)
  for p in ${paths[@]+"${paths[@]}"}; do
    owner=
    for m in "${packages[@]}"; do [[ "$p" == "$m"/* ]] && owner=$m; done
    [[ -n "$owner" ]] || { echo "packages.sh: $p is in no package of the client" >&2; exit 2; }
  done
  for m in "${packages[@]}"; do
    case "$which:$m" in
      modules:modules/* | shell:"$shell" | shell:edition/*) ;;
      modules:* | shell:*) continue ;;
    esac
    local own=()
    for p in ${paths[@]+"${paths[@]}"}; do [[ "$p" == "$m"/* ]] && own+=("${p#"$m"/}"); done
    if ((${#paths[@]})); then
      ((${#own[@]})) || continue
    elif [[ -z "$(find "$root/$m/test" -name '*_test.dart' -print -quit 2>/dev/null)" ]]; then
      continue
    fi
    run_package "$m" ${args[@]+"${args[@]}"} ${own[@]+"${own[@]}"} || failed+=("$m")
  done
  if ((${#failed[@]})); then
    echo "packages.sh: failed: ${failed[*]}" >&2
    return 1
  fi
}

mode="${1-}"
(($#)) && shift
case "$mode" in
  list) members ;;
  sources)
    while read -r m; do
      for d in lib test integration_api; do
        if [[ -d "$root/$m/$d" ]]; then echo "$m/$d"; fi
      done
    done < <(members)
    ;;
  test) test_packages all "$@" ;;
  test-modules) test_packages modules "$@" ;;
  test-shell) test_packages shell "$@" ;;
  *)
    sed -n '2,/^set /p' "${BASH_SOURCE[0]}" | sed '$d; s/^# \{0,1\}//' >&2
    exit 2
    ;;
esac
