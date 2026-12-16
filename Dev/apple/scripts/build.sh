#!/bin/zsh
# Builds the Rust core, its Swift bindings and XCFramework, the Xcode project and the Mac app.
#
#   scripts/build.sh            Debug app
#   scripts/build.sh release    Release app
#   scripts/build.sh core       only the core, bindings and XCFramework
#   scripts/build.sh test       SelfEchoKit's tests
#
# CARGO_TARGET_DIR is honored; it defaults to Dev/target. Xcode and SwiftPM build into
# SELFECHO_BUILD_DIR, which defaults to Dev/apple/build.
set -euo pipefail

apple="${0:A:h:h}"
dev="${apple:h}"
kit="$apple/Packages/SelfEchoKit"
generated="$kit/.generated"
target_dir="${CARGO_TARGET_DIR:-$dev/target}"
export CARGO_TARGET_DIR="$target_dir"
build_dir="${SELFECHO_BUILD_DIR:-$apple/build}"
# The C code in crates such as ring, BLAKE3 and SQLite otherwise targets the SDK's own macOS,
# and the linker warns for each of its objects. Only the target is pinned: MACOSX_DEPLOYMENT_TARGET
# would also reach the host's stripped proc-macro libraries in Release, which then fail to load.
export CFLAGS_aarch64_apple_darwin="-mmacosx-version-min=26.0"
if [[ -z "${DEVELOPER_DIR:-}" && -d /Applications/Xcode-beta.app ]]; then
  export DEVELOPER_DIR=/Applications/Xcode-beta.app/Contents/Developer
fi

# One entry per XCFramework slice: its name, then the Rust targets lipo joins into it.
# iOS adds "ios aarch64-apple-ios" and "ios-simulator aarch64-apple-ios-sim".
slices=(
  "macos aarch64-apple-darwin"
)

case "${1:-debug}" in
  debug) configuration=Debug; cargo_profile=debug; cargo_flags=() ;;
  release) configuration=Release; cargo_profile=release; cargo_flags=(--release) ;;
  core|test) configuration=Debug; cargo_profile=debug; cargo_flags=() ;;
  *)
    print -u2 "Usage: scripts/build.sh [debug|release|core|test]"
    exit 2
    ;;
esac

need() {
  if ! command -v "$1" >/dev/null; then
    print -u2 "$1 is missing. $2"
    exit 1
  fi
}
need cargo "Install Rust from https://rustup.rs."
need xcodegen "Install it with: brew install xcodegen"

# Copies a file only when its content changed, so Xcode does not rebuild what did not change.
place() {
  mkdir -p "${2:h}"
  cmp -s "$1" "$2" || cp "$1" "$2"
}

# Succeeds when the first file is missing or any of the others is newer.
stale() {
  local output="$1" input
  shift
  [[ -e "$output" ]] || return 0
  for input in "$@"; do
    [[ "$input" -nt "$output" ]] && return 0
  done
  return 1
}

build_core() {
  local triples=() slice parts
  for slice in "${slices[@]}"; do
    parts=(${=slice})
    triples+=("${parts[@]:1}")
  done
  for triple in "${(u)triples[@]}"; do
    rustup target list --installed | grep -qx "$triple" || {
      print -u2 "The Rust target $triple is missing. Add it with: rustup target add $triple"
      exit 1
    }
    print "Building the core for $triple ($cargo_profile)"
    (cd "$dev" && cargo build -p selfecho-ffi --lib --target "$triple" "${cargo_flags[@]}")
  done
}

generate_bindings() {
  local parts=(${=slices[1]})
  local dylib="$target_dir/${parts[2]}/$cargo_profile/libselfecho_ffi.dylib"
  local out="$generated/bindgen"
  stale "$out/selfecho_core.swift" "$dylib" || return 0
  print "Generating the Swift bindings"
  rm -rf "$out"
  (cd "$dev" && cargo run --quiet -p selfecho-ffi --features bindgen --bin selfecho-bindgen -- \
    generate --library "$dylib" --language swift --out-dir "$out")
  place "$out/selfecho_core.swift" "$generated/SelfEchoCore/selfecho_core.swift"
  place "$out/selfecho_coreFFI.h" "$generated/headers/selfecho_coreFFI.h"
  place "$out/selfecho_coreFFI.modulemap" "$generated/headers/module.modulemap"
}

make_xcframework() {
  local framework="$generated/selfecho_coreFFI.xcframework"
  local libraries=() slice lib parts inputs triple
  for slice in "${slices[@]}"; do
    parts=(${=slice})
    lib="$generated/libs/${parts[1]}/libselfecho_ffi.a"
    inputs=()
    for triple in "${parts[@]:1}"; do
      inputs+=("$target_dir/$triple/$cargo_profile/libselfecho_ffi.a")
    done
    # Compared by content, not time: switching between Debug and Release swaps an older file in.
    if (( ${#inputs} == 1 )); then
      place "${inputs[1]}" "$lib"
    else
      lipo -create "${inputs[@]}" -output "$lib.joined"
      place "$lib.joined" "$lib"
      rm "$lib.joined"
    fi
    libraries+=(-library "$lib" -headers "$generated/headers")
  done
  stale "$framework/Info.plist" "$generated"/libs/*/libselfecho_ffi.a "$generated"/headers/* || return 0
  print "Making the XCFramework"
  rm -rf "$framework"
  xcodebuild -create-xcframework "${libraries[@]}" -output "$framework" >/dev/null
}

build_core
generate_bindings
make_xcframework

case "${1:-debug}" in
  core)
    exit 0
    ;;
  test)
    xcrun swift test --package-path "$kit" --scratch-path "$build_dir/swiftpm"
    exit 0
    ;;
esac

cd "$apple"
xcodegen generate --spec project.yml --use-cache --quiet
derived="$build_dir/DerivedData"
xcodebuild -project selfEcho.xcodeproj -scheme selfEcho -configuration "$configuration" \
  -destination "platform=macOS,arch=arm64" -derivedDataPath "$derived" \
  -allowProvisioningUpdates -quiet build
app="$derived/Build/Products/$configuration/selfEcho.app"
print "$app"
