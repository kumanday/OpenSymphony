#!/usr/bin/env bash
# Local qualification never publishes a release or writes the normal app cache.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
cli="$(realpath "${1:?provide release CLI}")"
desktop="$(realpath "${2:?provide release desktop}")"
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
cp "$cli" "$root/opensymphony"
cp "$desktop" "$root/OpenSymphonyDesktop"
if grep -iE '^name = "(lib)?duckdb(-sys)?"' Cargo.lock apps/desktop/src-tauri/Cargo.lock; then
  echo "Legacy runtime dependency detected" >&2
  exit 1
fi
cargo tree --locked --edges normal >"$root/dependencies"
grep -F 'lbug v0.23.1' "$root/dependencies"
if grep -i duckdb "$root/dependencies"; then exit 1; fi
case "$(uname -s)" in
  Darwin)
    for app in "$root/opensymphony" "$root/OpenSymphonyDesktop"; do
      if [[ "${REQUIRE_DISTRIBUTION_SIGNATURE:-0}" == 1 ]]; then
        codesign -dv --verbose=4 "$app" 2>&1 | grep -F 'Authority=Developer ID Application:'
        spctl --assess --type execute "$app"
      else
        codesign --force --sign - "$app"
      fi
      codesign --verify --strict "$app"
      otool -L "$app" >>"$root/links"
    done ;;
  Linux)
    ldd "$root/opensymphony" >"$root/links"
    ldd "$root/OpenSymphonyDesktop" >>"$root/links" ;;
  *) echo 'This test requires Darwin or Linux' >&2; exit 1 ;;
esac
if grep -Ei 'duckdb|liblbug|not found' "$root/links"; then exit 1; fi
npm run package:release --workspace=@opensymphony/desktop -- --skip-build \
  --binary "$root/OpenSymphonyDesktop" --output-dir "$root/assets"
mkdir "$root/desktop" "$root/home"
tar xzf "$root"/assets/*.tar.gz -C "$root/desktop"
export HOME="$root/home"
unset OPENSYMPHONY_DESKTOP_BUNDLE_DIR OPENSYMPHONY_DESKTOP_INSTALL_PATH
cd "$root"
./opensymphony --version
./opensymphony app --bundle-dir "$root/desktop" --install-path "$root/cache" --no-update --install-only
./opensymphony app --install-path "$root/cache" --no-update --dry-run
