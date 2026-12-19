#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
serial=$1
action=$2
remote=/data/local/tmp/mimux-updater
tools="$ANDROID_HOME/build-tools/37.0.0"
platform="$ANDROID_HOME/platforms/android-37.0/android.jar"

device() { timeout 180 adb -s "$serial" "$@"; }
running() { device shell 'pidof mimux-updater' >/dev/null; }

compile() {
    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    javac --release 8 -classpath "$platform" -d "$work" ./*.java "$@"
    "$tools/d8" --lib "$platform" --min-api 27 --output "$work/worker.jar" "$work"/*.class
}

[[ $(device shell getprop ro.build.version.sdk) == 27 ]] || {
    echo "The USB-started updater needs Android 8.1" >&2
    exit 1
}
case "$action" in
    start)
        if running; then echo "Mimux updater already running"; exit 0; fi
        host=$(tailscale status --json | jq -er '.Self.DNSName | rtrimstr(".")')
        [[ $host =~ ^[a-z0-9.-]+\.ts\.net$ ]] || { echo "Missing Tailscale DNS name" >&2; exit 1; }
        compile
        device shell "umask 077; mkdir -p $remote && cd $remote && rm -f stop status"
        device push "$work/worker.jar" "$remote/worker.jar"
        device shell "cd $remote || exit 1; umask 077; export CLASSPATH=$remote/worker.jar; setsid app_process / --nice-name=mimux-updater AutoUpdate $host </dev/null >/dev/null 2>&1 &"
        for _ in {1..25}; do
            if running && device shell "test -s $remote/status"; then
                device shell "cat $remote/status"
                exit 0
            fi
            sleep 1
        done
        echo "Updater did not report a check within 25 seconds" >&2
        exit 1
        ;;
    status)
        if running; then echo "Running"; else echo "Stopped"; fi
        device shell "if test -f $remote/status; then cat $remote/status; fi"
        ;;
    stop)
        if ! running; then echo "Already stopped"; exit 0; fi
        device shell "touch $remote/stop"
        for _ in {1..60}; do
            if ! running; then echo "Stopped"; exit 0; fi
            sleep 1
        done
        echo "Stop requested. An active transfer or install may still be finishing." >&2
        exit 1
        ;;
    check)
        [[ $serial == emulator-* ]] || { echo "Check requires an emulator" >&2; exit 1; }
        apk=$3
        version=$("$tools/aapt2" dump badging "$apk" | sed -n "s/^package: .*versionCode='\\([0-9]*\\)'.*/\\1/p")
        [[ $version =~ ^[0-9]+$ ]]
        compile tests/UpdateCheck.java
        test_dir=$(device shell mktemp -d /data/local/tmp/mimux-check.XXXXXXXX)
        [[ $test_dir =~ ^/data/local/tmp/mimux-check\.[a-zA-Z0-9]+$ ]]
        trap 'rm -rf "$work"; device shell "rm -rf $test_dir"' EXIT
        device push "$work/worker.jar" "$test_dir/worker.jar"
        device push "$apk" "$test_dir/next.apk"
        device shell "CLASSPATH=$test_dir/worker.jar app_process / UpdateCheck $test_dir/next.apk $version"
        ;;
    *) echo "Expected start, status or stop" >&2; exit 1 ;;
esac
