# Libellus — macOS packaging

The macOS build is a `Libellus.app` bundle with the pdfium dylib inside it.
This file states the bundle layout, where the dylib sits, and the exact signing
and notarisation commands.

**No step here has been run.** Nothing in this repository has been compiled, and
no macOS toolchain is available in the environment the code was written in. The
commands are written down so the first person with a Mac and a Developer ID can
run them in order; every place where a toolchain detail is assumed is marked
`[VERIFY]`.

## Bundle layout

```
Libellus.app/
  Contents/
    Info.plist
    MacOS/
      libellus-app
      vendor/
        pdfium/
          mac-arm64/            (or mac-x64 on an Intel build)
            libpdfium.dylib
    Resources/
      AppIcon.icns              (optional; not authored in this repository)
```

**Where the dylib sits, and why there.** ADR-14 searches, in order,
`$LIBELLUS_PDFIUM_DIR`, `vendor/pdfium/<platform>/` beside the executable, the
executable's own directory, and the OS loader path. A GUI-launched app inherits
no shell environment, so `$LIBELLUS_PDFIUM_DIR` is not a packaging location; and
a copy in `Contents/Frameworks/` would not be searched at all. The executable is
`Contents/MacOS/libellus-app`, so the canonical directory beside it is
`Contents/MacOS/vendor/pdfium/<platform>/`. The platform tag must match the
architecture of the binary: `mac-arm64` for `aarch64-apple-darwin`, `mac-x64`
for `x86_64-apple-darwin`.

The library file name is `libpdfium.dylib` (`libellus-render/src/library.rs`).

## Build and assemble

Run from the repository root. `ARM_TARGET` is `aarch64-apple-darwin` on Apple
silicon and `x86_64-apple-darwin` on Intel; `PLATFORM` is the matching tag.

```sh
ARM_TARGET=aarch64-apple-darwin      # or x86_64-apple-darwin
PLATFORM=mac-arm64                   # or mac-x64

cargo build --manifest-path native/Cargo.toml -p libellus-app \
    --release --target "$ARM_TARGET"

# Fetch the pinned pdfium build into the directory the loader searches.
sh native/scripts/fetch-pdfium.sh --platform "$PLATFORM" \
    --dest "native/target/$ARM_TARGET/release"

APP=dist/Libellus.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "native/target/$ARM_TARGET/release/libellus-app" "$APP/Contents/MacOS/libellus-app"
mkdir -p "$APP/Contents/MacOS/vendor/pdfium/$PLATFORM"
cp "native/target/$ARM_TARGET/release/vendor/pdfium/$PLATFORM/libpdfium.dylib" \
   "$APP/Contents/MacOS/vendor/pdfium/$PLATFORM/libpdfium.dylib"
cp native/packaging/macos/Info.plist "$APP/Contents/Info.plist"
```

`Info.plist` beside this file is the minimal bundle description; change
`CFBundleIdentifier` only if a different bundle id is registered with Apple.

The pinned pdfium release is `bblanchon/pdfium-binaries` tag `chromium/8206`
(PDFium 161.0.8206.0); the asset URLs and licence are in `native/THIRD-PARTY.md`.

## Sign

Sign the dylib **before** the bundle. The hardened runtime (`--options runtime`)
is required for notarisation, and library validation accepts a dylib signed with
the same team identity as the app — which is why the dylib is signed here
rather than excepted.

```sh
IDENTITY="Developer ID Application: <TEAM NAME> (TEAMID)"

codesign --force --options runtime --timestamp \
    --sign "$IDENTITY" \
    "dist/Libellus.app/Contents/MacOS/vendor/pdfium/$PLATFORM/libpdfium.dylib"

codesign --force --options runtime --timestamp \
    --entitlements native/packaging/macos/entitlements.plist \
    --sign "$IDENTITY" \
    "dist/Libellus.app"

codesign --verify --deep --strict --verbose=2 "dist/Libellus.app"
codesign --display --verbose=4 "dist/Libellus.app"
```

`--verify --deep` is a diagnostic here, not the notarisation check; notarisation
still runs on the archive below.

## Package, notarise and staple

One-time keychain setup for `notarytool` (an app-specific password from the
Apple ID account page):

```sh
xcrun notarytool store-credentials "libellus-notary" \
    --apple-id "<apple-id@example.com>" \
    --team-id "<TEAMID>" \
    --password "<app-specific-password>"
```

Then, per release:

```sh
ditto -c -k --keepParent "dist/Libellus.app" "dist/Libellus.zip"

xcrun notarytool submit "dist/Libellus.zip" \
    --keychain-profile "libellus-notary" --wait

xcrun stapler staple "dist/Libellus.app"
xcrun stapler validate "dist/Libellus.app"

spctl --assess --type execute --verbose=4 "dist/Libellus.app"
```

For a DMG instead of a zip, create it after signing, then submit the DMG and
staple the DMG:

```sh
hdiutil create -volname "Libellus" -srcfolder "dist/Libellus.app" \
    -ov -format UDZO "dist/Libellus.dmg"
codesign --force --timestamp --sign "$IDENTITY" "dist/Libellus.dmg"
xcrun notarytool submit "dist/Libellus.dmg" \
    --keychain-profile "libellus-notary" --wait
xcrun stapler staple "dist/Libellus.dmg"
```

## `[VERIFY]` notes

- **Toolchain availability.** `codesign`, `notarytool`, `stapler` and `spctl`
  come from the Xcode command line tools; the commands above assume a signed-in
  Apple Developer account and a Developer ID Application certificate in the
  login keychain. None of this can be exercised here.
- **Info.plist keys.** `LSMinimumSystemVersion` is set to `11.0`. Raise it if a
  dependency needs a newer macOS; the key is in `Info.plist`, not in code.
- **Hardened runtime and the GPU backend.** eframe/egui on macOS renders through
  wgpu/Metal, which does not require a JIT entitlement. If a future GPU backend
  does, add the entitlement to `entitlements.plist` with the reason recorded
  there; the plist currently denies `allow-jit` explicitly so a default cannot
  change silently.
- **Quarantine on a downloaded dylib.** `fetch-pdfium.sh` installs the dylib
  with the quarantine flag a browser download carries only if the archive was
  fetched by a quarantining tool; inside the signed bundle the flag is cleared
  by `codesign` and the staple. For a local developer run outside the bundle,
  `xattr -d com.apple.quarantine` on the dylib is the usual fix if Gatekeeper
  refuses it.
- **Library validation.** If the dylib is signed with a different team identity
  than the app, add `com.apple.security.cs.disable-library-validation` to
  `entitlements.plist` and say so there. The default assumes one identity.
