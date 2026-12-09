package com.qiiin.orendex;

import android.content.Context;
import android.content.SharedPreferences;

import java.io.BufferedReader;
import java.io.File;
import java.io.IOException;
import java.io.InputStreamReader;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.TimeUnit;

/**
 * Optional Magisk/root helper.
 *
 * Security boundary: callers can only choose one of the fixed actions below.
 * There is deliberately no API that accepts a shell command or any other
 * caller-controlled parameter. The companion HTTP server binds to localhost
 * and is reached from the desktop only through an ADB forward.
 */
final class RootManager {
    enum Action {
        ENABLE_NOTIFICATION_LISTENER(
                "cmd notification allow_listener "
                        + "com.qiiin.orendex/com.qiiin.orendex.OrenNotificationListener"),
        WAKE_DEVICE("input keyevent 224"),
        PREPARE_FILES(
                "mkdir -p /sdcard/Download/OrenDex && chmod 755 /sdcard/Download/OrenDex"),
        SCREENSHOT(
                "mkdir -p /sdcard/Download/OrenDex && "
                        + "screencap -p /sdcard/Download/OrenDex/root-screenshot.png"),
        RESTART_COMPANION(
                "am force-stop com.qiiin.orendex; "
                        + "am start -n com.qiiin.orendex/.MainActivity");

        final String command;

        Action(String command) {
            this.command = command;
        }
    }

    static final class Status {
        final boolean suPresent;
        final boolean enabled;
        final boolean granted;
        final String uid;
        final String message;

        Status(boolean suPresent, boolean enabled, boolean granted, String uid, String message) {
            this.suPresent = suPresent;
            this.enabled = enabled;
            this.granted = granted;
            this.uid = uid;
            this.message = message;
        }

        String toTsv() {
            return (suPresent ? "1" : "0") + "\t"
                    + (enabled ? "1" : "0") + "\t"
                    + (granted ? "1" : "0") + "\t"
                    + clean(uid) + "\t"
                    + clean(message) + "\n";
        }
    }

    static final class Result {
        final boolean ok;
        final String output;
        final String message;

        Result(boolean ok, String output, String message) {
            this.ok = ok;
            this.output = output;
            this.message = message;
        }
    }

    private static final String PREFS = "orendex-root";
    private static final String PREF_ENABLED = "root_enabled";
    private static final String QUERY_LAUNCHABLE =
            "cmd package query-activities --brief "
                    + "-a android.intent.action.MAIN "
                    + "-c android.intent.category.LAUNCHER";

    private final SharedPreferences preferences;
    // Static so MainActivity and CompanionService share the same state.
    private static volatile boolean granted;
    private static volatile String uid = "";
    private static volatile String message = "Root opsional belum diaktifkan";

    RootManager(Context context) {
        preferences = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
        if (isEnabled()) {
            message = "Root pernah diizinkan; menunggu pemeriksaan companion";
        }
    }

    boolean isEnabled() {
        return preferences.getBoolean(PREF_ENABLED, false);
    }

    boolean isGranted() {
        return granted;
    }

    Status status() {
        return new Status(suPresent(), isEnabled(), granted, uid, message);
    }

    /**
     * Requests root. This is the only operation that may show a Magisk
     * prompt, and it is called only from the companion UI, the desktop's
     * explicit root button, or on service start after the user previously
     * enabled root mode.
     */
    synchronized Status requestRoot() {
        preferences.edit().putBoolean(PREF_ENABLED, true).apply();
        if (!suPresent()) {
            granted = false;
            uid = "";
            message = "Binary su tidak ditemukan; memakai mode non-root";
            return status();
        }
        Result result = runFixed("id -u", 20);
        String value = result.output.trim();
        if (result.ok && "0".equals(value)) {
            granted = true;
            uid = value;
            message = "Root aktif (uid 0)";
        } else {
            granted = false;
            uid = value;
            message = result.message.isEmpty()
                    ? "Root ditolak atau belum diizinkan; memakai mode non-root"
                    : result.message + "; memakai mode non-root";
        }
        return status();
    }

    synchronized Result run(Action action) {
        if (!isEnabled()) {
            return new Result(false, "", "Mode root belum diaktifkan");
        }
        if (!granted) {
            Status checked = requestRoot();
            if (!checked.granted) {
                return new Result(false, "", checked.message);
            }
        }
        Result result = runFixed(action.command, 15);
        if (!result.ok) {
            message = result.message;
        }
        return result;
    }

    /**
     * Fixed root query used only to discover launchable components that
     * package visibility may have hidden from the companion process.
     */
    synchronized Result queryLaunchable() {
        if (!isEnabled() || !granted) {
            return new Result(false, "", "Root belum aktif");
        }
        return runFixed(QUERY_LAUNCHABLE, 15);
    }

    private boolean suPresent() {
        String[] candidates = {
                "/system/bin/su",
                "/system/xbin/su",
                "/sbin/su",
                "/debug_ramdisk/su"
        };
        for (String candidate : candidates) {
            if (new File(candidate).exists()) return true;
        }
        // Magisk can expose su through PATH without one of the paths above.
        String path = System.getenv("PATH");
        if (path != null) {
            for (String directory : path.split(":")) {
                if (!directory.isEmpty() && new File(directory, "su").exists()) {
                    return true;
                }
            }
        }
        return false;
    }

    private Result runFixed(String command, int timeoutSeconds) {
        Process process = null;
        try {
            process = new ProcessBuilder("su", "-c", command)
                    .redirectErrorStream(true)
                    .start();
            Process running = process;
            StringBuilder output = new StringBuilder();
            Thread reader = new Thread(() -> {
                try (BufferedReader lines = new BufferedReader(
                        new InputStreamReader(running.getInputStream(), StandardCharsets.UTF_8))) {
                    String line;
                    while ((line = lines.readLine()) != null) {
                        if (output.length() < 262_144) {
                            output.append(line).append('\n');
                        }
                    }
                } catch (IOException ignored) {
                }
            }, "orendex-root-output");
            reader.start();
            boolean finished = process.waitFor(timeoutSeconds, TimeUnit.SECONDS);
            if (!finished) {
                process.destroyForcibly();
                reader.join(1_000);
                return new Result(false, output.toString(),
                        "Permintaan root timeout; periksa prompt Magisk");
            }
            reader.join(2_000);
            int exit = process.exitValue();
            if (exit == 0) {
                return new Result(true, output.toString(), "");
            }
            String detail = output.toString().trim();
            return new Result(false, output.toString(),
                    detail.isEmpty() ? "Perintah root gagal (exit " + exit + ")" : detail);
        } catch (IOException error) {
            return new Result(false, "", "Gagal menjalankan su: " + error.getMessage());
        } catch (InterruptedException error) {
            Thread.currentThread().interrupt();
            if (process != null) process.destroyForcibly();
            return new Result(false, "", "Permintaan root terputus");
        }
    }

    private static String clean(String value) {
        return value == null ? "" : value.replace('\t', ' ')
                .replace('\n', ' ')
                .replace('\r', ' ')
                .trim();
    }
}
