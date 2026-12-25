#!/usr/bin/env bash
set -euo pipefail

SCRIPT_PATH="$(readlink -f -- "${BASH_SOURCE[0]}")"
SCRIPT_DIR="$(cd -- "$(dirname -- "$SCRIPT_PATH")" && pwd)"
SKILL_ROOT="$(cd -- "$SCRIPT_DIR/.." && pwd)"
BUNDLED_T40_ROOT="$SKILL_ROOT/assets/t40-bundle"
DEVELOPMENT_T40_ROOT="$(cd -- "$SKILL_ROOT/../.." && pwd)"
if [[ -d "$BUNDLED_T40_ROOT/camera" && -d "$BUNDLED_T40_ROOT/audio" ]]; then
    DEFAULT_T40_ROOT="$BUNDLED_T40_ROOT"
else
    DEFAULT_T40_ROOT="$DEVELOPMENT_T40_ROOT"
fi
T40_ROOT="${T40_BUNDLE_ROOT:-$DEFAULT_T40_ROOT}"
CAMERA_DIR="$T40_ROOT/camera"
AUDIO_DIR="$T40_ROOT/audio"
PERSISTENCE_DIR="$T40_ROOT/persistence"
BOOT_LOGO_DIR="$T40_ROOT/boot-logo"

usage() {
    cat <<'EOF'
Usage: t40-agent-helper.sh ACTION

Global:
  status             Validate device identity and show concise global state
  bundle-verify      Verify every packaged file locally; no device required
  post-boot          Fallback: start missing camera and audio helpers manually
  verify             Require safe global runtime state
  restore-runtime    Stop audio boost and restore stock camera service

Persistence:
  persistence-verify       Verify the installed boot hook and automatic runtime
  persistence-data-install Install only the root-owned /data autostart bundle

Camera:
  camera-install     Install the validated camera bundle under /data/local/tmp
  camera-start       Start the arm64 HAL3 provider
  camera-verify      Require two cameras and safe provider state
  camera-diagnose    Show first useful camera/linker/pipeline errors
  camera-restore     Restore the stock camera service

Audio:
  audio-install      Install the validated headset helper under /data/local/tmp
  audio-start        Start the +6 dB headset helper
  audio-status       Show jack, amplifiers, gains and daemon state
  audio-stop         Stop helper and restore stock +2 dB when jack is plugged

Other:
  logo-status        Inspect raw logo and Android bootanimation without writing
  apps-status        List relevant installed application packages

Set ANDROID_SERIAL when more than one ADB device is connected.
Set T40_BUNDLE_ROOT only to override the bundled assets deliberately.
EOF
}

require_bundle() {
    [[ -d "$CAMERA_DIR/runtime/host" ]] || {
        printf 'Missing camera context under %s\n' "$CAMERA_DIR" >&2
        exit 1
    }
    [[ -d "$AUDIO_DIR/runtime/host" ]] || {
        printf 'Missing audio context under %s\n' "$AUDIO_DIR" >&2
        exit 1
    }
    [[ -d "$PERSISTENCE_DIR/runtime/host" ]] || {
        printf 'Missing persistence context under %s\n' "$PERSISTENCE_DIR" >&2
        exit 1
    }
    local context
    for context in "$CAMERA_DIR" "$AUDIO_DIR" "$PERSISTENCE_DIR"; do
        [[ -f "$context/MANIFEST.sha256" ]] || {
            printf 'Missing manifest under %s\n' "$context" >&2
            exit 1
        }
        (cd "$context" && sha256sum -c MANIFEST.sha256 >/dev/null) || {
            printf 'Refusing to use a modified bundle: %s\n' "$context" >&2
            exit 1
        }
    done
}

bundle_verify() {
    local context tablet
    if [[ -f "$SKILL_ROOT/MANIFEST.sha256" ]]; then
        printf 'Verifying skill manifest %s\n' "$SKILL_ROOT"
        (cd "$SKILL_ROOT" && sha256sum -c MANIFEST.sha256)
    fi
    for context in "$CAMERA_DIR" "$AUDIO_DIR" "$PERSISTENCE_DIR" "$BOOT_LOGO_DIR"; do
        [[ -f "$context/MANIFEST.sha256" ]] || {
            printf 'Missing manifest under %s\n' "$context" >&2
            exit 1
        }
        printf 'Verifying %s\n' "$context"
        (cd "$context" && sha256sum -c MANIFEST.sha256)
    done
    for tablet in \
        "$CAMERA_DIR/runtime/tablet" \
        "$AUDIO_DIR/runtime/tablet" \
        "$PERSISTENCE_DIR/runtime/tablet"; do
        printf 'Verifying tablet payload %s\n' "$tablet"
        (cd "$tablet" && sha256sum -c SHA256SUMS)
    done
    printf 'OK: all packaged T40 resources match their manifests.\n'
}

require_t40() {
    adb root
    adb wait-for-device

    local identity serial board hardware release
    identity="$(adb shell id | tr -d '\r')"
    serial="$(adb get-serialno | tr -d '\r')"
    board="$(adb shell getprop ro.product.board | tr -d '\r')"
    hardware="$(adb shell getprop ro.hardware | tr -d '\r')"
    release="$(adb shell getprop ro.build.version.release | tr -d '\r')"

    printf 'SERIAL=%s\n%s\nBOARD=%s HARDWARE=%s ANDROID=%s\n' \
        "$serial" "$identity" "$board" "$hardware" "$release"

    [[ "$identity" == uid=0* ]] || {
        printf 'STOP: adb shell is not root.\n' >&2
        exit 1
    }
    [[ "$board" == k63v2_64_bsp && "$hardware" == mt6763 ]] || {
        printf 'STOP: connected device is not the proven CRELANDER T40 target.\n' >&2
        exit 1
    }
}

camera_count() {
    timeout 90 adb shell dumpsys media.camera 2>/dev/null \
        | sed -n 's/^Number of camera devices: //p' | head -1
}

camera_bundle_ok() {
    local expected relative actual
    while read -r expected relative; do
        [[ -n "$expected" && -n "$relative" ]] || continue
        actual="$(adb shell sha256sum "/data/local/tmp/t40-camera/$relative" \
            2>/dev/null | awk '{print $1}' | tr -d '\r')"
        [[ "$actual" == "$expected" ]] || return 1
    done <"$CAMERA_DIR/runtime/tablet/SHA256SUMS"
    expected="$(sha256sum "$CAMERA_DIR/runtime/tablet/start-camera64-device.sh" \
        | awk '{print $1}')"
    actual="$(adb shell sha256sum \
        /data/local/tmp/t40-camera/start-camera64-device.sh 2>/dev/null \
        | awk '{print $1}' | tr -d '\r')"
    [[ "$actual" == "$expected" ]] || return 1
    adb shell test -x /data/local/tmp/t40-camera/start-camera64-device.sh
}

status() {
    require_t40
    adb shell '
echo MODEL=$(getprop ro.product.model)
echo SELINUX=$(getenforce)
echo HAL=\<$(getprop persist.vendor.mtkcam.aosp_hal_version)\>
echo STOCK_CAMERA=$(getprop init.svc.camerahalserver)
echo STOCK_CAMERA_PID=$(pidof camerahalserver)
echo CAMERA64_PID=$(pidof camerahalserver64_cbridge)
echo AUDIO_GAIN_PID=$(pidof t40_headset_gain)
echo PHH_ON_BOOT=$(getprop init.svc.phh_on_boot)
echo BOOT_COMPLETED=$(getprop sys.boot_completed)
echo AUDIO_SAFE=$(settings get global audio_safe_volume_state 2>/dev/null)
tinymix "Headphone Plugged In" 2>/dev/null || true
tinymix "Ext_Speaker_Amp_Switch" 2>/dev/null || true
tinymix "Headset_PGAL_GAIN" 2>/dev/null || true
tinymix "Headset_PGAR_GAIN" 2>/dev/null || true
'
    printf 'CAMERA_COUNT=%s\n' "$(camera_count)"
}

camera_verify() {
    require_t40
    local dump hal enforcing pid
    dump="$(timeout 90 adb shell dumpsys media.camera)"
    hal="$(adb shell getprop persist.vendor.mtkcam.aosp_hal_version | tr -d '\r')"
    enforcing="$(adb shell getenforce | tr -d '\r')"
    pid="$(adb shell pidof camerahalserver64_cbridge 2>/dev/null \
        | tr -d '\r' || true)"

    grep -F 'Number of camera devices: 2' >/dev/null <<<"$dump"
    grep -F 'Number of normal camera devices: 2' >/dev/null <<<"$dump"
    [[ -z "$hal" ]] || { printf 'HAL override is not empty: %s\n' "$hal" >&2; exit 1; }
    [[ "$enforcing" == Enforcing ]] || { printf 'SELinux is %s\n' "$enforcing" >&2; exit 1; }
    [[ -n "$pid" ]] || { printf 'Provider64 is not running.\n' >&2; exit 1; }
    printf 'OK camera: provider64=%s cameras=2 HAL=<> SELinux=Enforcing\n' "$pid"
}

camera_diagnose() {
    require_t40
    adb logcat -d -v threadtime | rg -n -C 3 \
      'cannot locate symbol|dlopen failed|Unsupported HIDL|libmtkcam_device3|cannot find node|ConfigHandler.*err:|PipelineModel.*configure|configureStreamsLocked|startPreview failed|HIDL_FETCH|registerAsService|DEBUG.*backtrace|FATAL EXCEPTION|avc: denied' \
      | tail -320 || true
}

audio_verify() {
    require_t40
    local pid enforcing jack left_amp right_amp left right
    pid="$(adb shell pidof t40_headset_gain 2>/dev/null \
        | tr -d '\r' || true)"
    enforcing="$(adb shell getenforce | tr -d '\r')"
    jack="$(adb shell "tinymix 'Headphone Plugged In'" 2>/dev/null | tr -d '\r')"
    left_amp="$(adb shell "tinymix 'Audio_Amp_L_Switch'" 2>/dev/null | tr -d '\r')"
    right_amp="$(adb shell "tinymix 'Audio_Amp_R_Switch'" 2>/dev/null | tr -d '\r')"
    left="$(adb shell "tinymix 'Headset_PGAL_GAIN'" 2>/dev/null | tr -d '\r')"
    right="$(adb shell "tinymix 'Headset_PGAR_GAIN'" 2>/dev/null | tr -d '\r')"

    [[ -n "$pid" ]] || { printf 'Headset gain helper is not running.\n' >&2; exit 1; }
    [[ "$enforcing" == Enforcing ]] || { printf 'SELinux is %s\n' "$enforcing" >&2; exit 1; }
    if grep -Fq '>On' <<<"$jack" &&
       grep -Fq '>On' <<<"$left_amp" &&
       grep -Fq '>On' <<<"$right_amp"; then
        grep -Fq '>6Db' <<<"$left"
        grep -Fq '>6Db' <<<"$right"
    fi
    printf 'OK audio: helper=%s SELinux=Enforcing\n%s\n%s\n%s\n%s\n%s\n' \
        "$pid" "$jack" "$left_amp" "$right_amp" "$left" "$right"
}

post_boot() {
    require_bundle
    require_t40
    local count camera_pid audio_pid
    count="$(camera_count)"
    camera_pid="$(adb shell pidof camerahalserver64_cbridge 2>/dev/null \
        | tr -d '\r' || true)"
    audio_pid="$(adb shell pidof t40_headset_gain 2>/dev/null \
        | tr -d '\r' || true)"

    if ! camera_bundle_ok; then
        printf 'Camera bundle missing or different; installing validated copy.\n'
        "$CAMERA_DIR/runtime/host/install-data-bundle.sh"
    fi

    if [[ "$count" == 2 && -n "$camera_pid" ]]; then
        printf 'Camera helper already healthy; leaving it untouched.\n'
    else
        "$CAMERA_DIR/runtime/host/start-camera64.sh"
    fi

    if [[ -n "$audio_pid" ]]; then
        printf 'Audio helper already running; leaving it untouched.\n'
    else
        "$AUDIO_DIR/runtime/host/start-headset-gain.sh"
    fi

    camera_verify
    audio_verify
}

persistence_verify() {
    require_bundle
    require_t40

    local expected_hook actual_hook hook_meta script_meta directory_meta label markers
    expected_hook=9c5be599d2d271afc04c9572bd28eec6dafe2d441dc79ef1a9eb668b437a8aac
    actual_hook="$(adb shell sha256sum /system/bin/phh-on-boot.sh \
        | awk '{print $1}' | tr -d '\r')"
    hook_meta="$(adb shell "stat -c '%a:%u:%g' /system/bin/phh-on-boot.sh" \
        | tr -d '\r')"
    script_meta="$(adb shell "stat -c '%a:%u:%g' /data/local/tmp/t40-persistence/t40-autostart.sh" \
        | tr -d '\r')"
    directory_meta="$(adb shell "stat -c '%a:%u:%g' /data/local/tmp/t40-persistence" \
        | tr -d '\r')"
    label="$(adb shell ls -lZ /system/bin/phh-on-boot.sh | tr -d '\r')"
    markers="$(adb shell "grep -c '^# T40_PERSISTENCE_BEGIN$' /system/bin/phh-on-boot.sh" \
        | tr -d '\r')"

    [[ "$actual_hook" == "$expected_hook" ]] || {
        printf 'Unexpected PHH hook hash: %s\n' "$actual_hook" >&2
        exit 1
    }
    [[ "$hook_meta" == 755:0:2000 ]] || {
        printf 'Unsafe PHH hook metadata: %s\n' "$hook_meta" >&2
        exit 1
    }
    [[ "$script_meta" == 700:0:0 && "$directory_meta" == 700:0:0 ]] || {
        printf 'Unsafe persistence data metadata: dir=%s script=%s\n' \
            "$directory_meta" "$script_meta" >&2
        exit 1
    }
    grep -Fq 'u:object_r:phhsu_exec:s0' <<<"$label"
    [[ "$markers" == 1 ]] || {
        printf 'Expected exactly one persistence hook, got %s.\n' "$markers" >&2
        exit 1
    }
    adb shell 'cd /data/local/tmp/t40-persistence && sha256sum -c SHA256SUMS'
    camera_verify
    audio_verify
    printf 'OK persistence: hook=%s data=root:root/0700 automatic runtime healthy\n' \
        "$actual_hook"
}

logo_status() {
    require_t40
    adb shell '
echo RAW_LOGO=$(readlink -f /dev/block/by-name/logo 2>/dev/null)
echo RAW_LOGO_SIZE=$(blockdev --getsize64 /dev/block/by-name/logo 2>/dev/null)
timeout 20 sha256sum /dev/block/by-name/logo 2>/dev/null || true
for f in /data/local/bootanimation.zip /system/media/bootanimation.zip /product/media/bootanimation.zip /vendor/media/bootanimation.zip; do
  if [ -e "$f" ]; then
    ls -lZ "$f"
    sha256sum "$f"
  fi
done
'
}

apps_status() {
    require_t40
    adb shell pm list packages | sort | rg -i \
        'youtube|soundcloud|camera|lineage|audiofx' || true
}

restore_runtime() {
    require_bundle
    require_t40
    "$AUDIO_DIR/runtime/host/stop-headset-gain.sh"
    "$CAMERA_DIR/runtime/host/restore-stock-camera.sh"
}

action="${1:-}"
case "$action" in
    status) status ;;
    bundle-verify) bundle_verify ;;
    post-boot) post_boot ;;
    verify) camera_verify; audio_verify ;;
    persistence-verify) persistence_verify ;;
    persistence-data-install) require_bundle; require_t40; exec "$PERSISTENCE_DIR/runtime/host/install-data-bundle.sh" ;;
    camera-install) require_bundle; require_t40; exec "$CAMERA_DIR/runtime/host/install-data-bundle.sh" ;;
    camera-start) require_bundle; require_t40; exec "$CAMERA_DIR/runtime/host/start-camera64.sh" ;;
    camera-verify) camera_verify ;;
    camera-diagnose) camera_diagnose ;;
    camera-restore) require_bundle; require_t40; exec "$CAMERA_DIR/runtime/host/restore-stock-camera.sh" ;;
    audio-install) require_bundle; require_t40; exec "$AUDIO_DIR/runtime/host/install-headset-gain.sh" ;;
    audio-start) require_bundle; require_t40; exec "$AUDIO_DIR/runtime/host/start-headset-gain.sh" ;;
    audio-status) require_bundle; require_t40; exec "$AUDIO_DIR/runtime/host/status-headset-gain.sh" ;;
    audio-stop) require_bundle; require_t40; exec "$AUDIO_DIR/runtime/host/stop-headset-gain.sh" ;;
    logo-status) logo_status ;;
    apps-status) apps_status ;;
    restore-runtime) restore_runtime ;;
    -h|--help|help|'') usage ;;
    *) usage >&2; exit 2 ;;
esac
