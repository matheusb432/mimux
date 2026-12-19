set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set working-directory := '..'
set positional-arguments

gradle_project := 'crates/mimux-android/android'
abis_supported := 'armeabi-v7a arm64-v8a x86 x86_64'
signing_properties := env('MIMUX_ANDROID_SIGNING', '')

_default:
    @just --list android

# Build the release APKs for the given ABIs, all of them by default, signed with the release key whose properties file MIMUX_ANDROID_SIGNING names, into the Gradle project's app/build/outputs/apk/release/, with the fingerprint of their sources after a + in their version name and a new version code for each build.
[script('bash')]
build *abis:
    set -Eeuo pipefail
    just android _require-toolchain
    version_code=$(cargo run --quiet -p xtask -- android version-code)
    just android _build "$version_code" "$@"

[script('bash')]
_build version_code *abis:
    set -Eeuo pipefail
    version_code=$1
    shift
    [[ -n {{ quote(signing_properties) }} ]] || { echo "release builds need MIMUX_ANDROID_SIGNING set to the release key's properties file" >&2; exit 1; }
    [[ -f {{ quote(signing_properties) }} ]] || { echo "no release key properties file at {{ signing_properties }}, which MIMUX_ANDROID_SIGNING names" >&2; exit 1; }
    abis=("$@")
    ((${#abis[@]})) || abis=({{ abis_supported }})
    source_fingerprint=$(cargo run --quiet -p xtask -- android source-fingerprint)
    just android _rust-library "${abis[@]}"
    (IFS=,; {{ gradle_project }}/gradlew -p {{ gradle_project }} --quiet -Pmimux.abis="${abis[*]}" \
      -Pmimux.signing={{ quote(signing_properties) }} -Pmimux.sourceFingerprint="$source_fingerprint" \
      -Pmimux.versionCode="$version_code" assembleRelease)
    for abi in "${abis[@]}"; do ls {{ gradle_project }}/app/build/outputs/apk/release/app-"$abi"-release.apk; done

# Build the APK for the device with this adb serial and install it there, replacing an earlier install, then write the device's computer list as `computers` does.
install serial:
    just android _install "$1"
    just android computers "$1"

# Publish a build of these sources to this box's server, where phones update themselves from, reusing a current build when its APKs are present and its version is suitable; then update the app on each phone attached over USB that already has it, when its sources changed since the build there: exempt it from battery optimisation again, refresh a USB-managed computer list, install the build, and check that its wake relay runs. Prints why in one line when it skips.
update:
    @cargo run --quiet -p xtask -- android update

# Write the computer list onto the device with this adb serial from this box's Mimux configuration: each machine with a wake entry under `[remote]`, naming each machine it leaves out.
computers serial:
    @cargo run --quiet -p xtask -- android computers "$1"

# Start the installed app on the device with this adb serial.
run serial:
    adb -s "$1" shell am start -n "$(just android _application-id)/.MainActivity"

# Restart the installed app on the device with this adb serial and check that it draws its home screen, saving the screenshot as .artifacts/android/<serial>-home.png.
check serial:
    mkdir -p .artifacts/android
    MIMUX_ANDROID_SERIAL="$1" MIMUX_ANDROID_APPLICATION_ID="$(just android _application-id)" \
      MIMUX_ANDROID_SCREENSHOT="$PWD/.artifacts/android/$1-home.png" \
      cargo nextest run --locked -p mimux-android --test integration --run-ignored only device::

# Lint the Android build: Clippy on the library built for the phone's ABI, then Android lint on the Gradle project.
[script('bash')]
lint:
    set -Eeuo pipefail
    just android _require-toolchain
    just android _cargo-ndk -t armeabi-v7a -- clippy --locked --release -p mimux-android --lib -- -D warnings
    abis=({{ abis_supported }})
    (IFS=,; {{ gradle_project }}/gradlew -p {{ gradle_project }} --quiet -Pmimux.abis="${abis[*]}" lintRelease)

# Draw every screen in both languages with Slint's software renderer on this box, as PNGs in .artifacts/android-render/.
render:
    mkdir -p .artifacts/android-render
    MIMUX_ANDROID_RENDER_DIRECTORY="$PWD/.artifacts/android-render" cargo nextest run --locked -p mimux-android --test integration render::

# Check the wake relay's page in headless WebKit at the iPhone 11's size, in both languages and colour schemes, against the relay on this box with stand-ins for the phone's networks and packets, writing screenshots into `output`.
page-check output='.artifacts/android-relay-page':
    PLAYWRIGHT_DRIVER_CACHE_DIR="$PWD/.cache/playwright-driver" cargo run --locked -p mimux-browser-benchmarks --bin install-browsers -- webkit
    MIMUX_ANDROID_RELAY_PAGE_DIRECTORY="$(realpath -m "$1")" PLAYWRIGHT_DRIVER_CACHE_DIR="$PWD/.cache/playwright-driver" \
      cargo nextest run --locked -p mimux-android --test integration --run-ignored only relay_page::

# Build the library for each ABI into the Gradle project's jniLibs, which holds only these ABIs afterwards.
[script('bash')]
_rust-library *abis:
    set -Eeuo pipefail
    rm -rf {{ gradle_project }}/app/src/main/jniLibs
    targets=()
    for abi in "$@"; do targets+=(-t "$abi"); done
    # The workspace builds the library as an rlib; Gradle packages it as a shared object.
    just android _cargo-ndk "${targets[@]}" -o {{ gradle_project }}/app/src/main/jniLibs \
      -- rustc --locked --release -p mimux-android --lib --crate-type cdylib

# Run cargo-ndk with the environment Slint's Android build needs: cargo-ndk's options, then -- and Cargo's.
[script('bash')]
_cargo-ndk *arguments:
    set -Eeuo pipefail
    options=()
    while (($#)) && [[ $1 != -- ]]; do options+=("$1"); shift; done
    shift
    platform=$(sed -n 's/^mimux\.minSdk=//p' {{ gradle_project }}/gradle.properties)
    # Skia publishes no prebuilt libraries for 32-bit ARM or x86, so it builds from source for every ABI.
    # Slint's backend compiles its Java helper against the SDK's android.jar with these build tools.
    ANDROID_NDK="$ANDROID_NDK_ROOT" FORCE_SKIA_BUILD=1 \
      ANDROID_JAR="$ANDROID_HOME/platforms/android-37.0/android.jar" ANDROID_BUILD_TOOLS_VERSION=37.0.0 \
      cargo ndk --platform "$platform" "${options[@]}" "$@"

# Build the APK for the device with this adb serial and install it there, replacing an earlier install.
[script('bash')]
_install serial:
    set -Eeuo pipefail
    abi=$(just android _device-abi "$1")
    just android _require-toolchain
    version_code=$(cargo run --quiet -p xtask -- android version-code "$1")
    just android _build "$version_code" "$abi"
    timeout 600 adb -s "$1" install -r {{ gradle_project }}/app/build/outputs/apk/release/app-"$abi"-release.apk

_application-id:
    @sed -n 's/^mimux\.applicationId=//p' {{ gradle_project }}/gradle.properties

# The first ABI the device runs that the app builds for.
[script('bash')]
_device-abi serial:
    set -Eeuo pipefail
    for abi in $(adb -s "$1" shell getprop ro.product.cpu.abilist | tr -d '\r' | tr , ' '); do
      if [[ " {{ abis_supported }} " == *" $abi "* ]]; then echo "$abi"; exit 0; fi
    done
    echo "device $1 runs none of: {{ abis_supported }}" >&2
    exit 1

# The Android build needs the Android SDK and NDK, at the versions the Gradle project's app/build.gradle.kts names, and the cargo-ndk mise.toml pins.
[script('bash')]
_require-toolchain:
    set -Eeuo pipefail
    missing=()
    [[ -n ${ANDROID_HOME-} && -d ${ANDROID_HOME-} ]] || missing+=(ANDROID_HOME)
    [[ -n ${ANDROID_NDK_ROOT-} && -d ${ANDROID_NDK_ROOT-} ]] || missing+=(ANDROID_NDK_ROOT)
    command -v cargo-ndk >/dev/null || missing+=(cargo-ndk)
    if ((${#missing[@]})); then
      echo "the Android build needs the Android SDK, its NDK and cargo-ndk; missing: ${missing[*]}" >&2
      exit 1
    fi

# Start, inspect or stop automatic updates over Tailscale on an Android 8.1 phone connected via USB.
auto-update serial action="status":
    @bash crates/mimux-android/auto-update/manage.sh "$1" "$2"

# Exercise APK validation and a signed upgrade on the Android 8.1 emulator with an older release installed.
auto-update-check serial apk:
    @bash crates/mimux-android/auto-update/manage.sh "$1" check "$(realpath "$2")"
