package com.qiiin.orendex;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.Service;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.content.Intent;
import android.content.ComponentName;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageManager;
import android.content.pm.ResolveInfo;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.drawable.BitmapDrawable;
import android.graphics.drawable.Drawable;
import android.os.IBinder;
import android.util.Base64;

import java.io.BufferedReader;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.text.SimpleDateFormat;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.Date;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;

public class CompanionService extends Service {
    private volatile boolean running;
    private ServerSocket serverSocket;
    private Thread thread;
    private volatile String cachedApps;
    private volatile long cachedAppsAt;
    private RootManager rootManager;

    @Override
    public void onCreate() {
        super.onCreate();
        startAsForeground();
        rootManager = new RootManager(this);
        running = true;
        if (rootManager.isEnabled()) {
            // Root was explicitly enabled before; Magisk should remember the
            // grant. Never prompt merely because the service first starts.
            new Thread(rootManager::requestRoot, "orendex-root-check").start();
        }
        thread = new Thread(this::serve, "orendex-companion-server");
        thread.start();
    }

    private void startAsForeground() {
        // Tanpa foreground service, Android nge-freeze proses cached lan
        // HTTP companion timeout sanajan proses isih ana.
        try {
            NotificationManager manager = getSystemService(NotificationManager.class);
            if (manager != null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                manager.createNotificationChannel(new NotificationChannel(
                        "orendex-companion",
                        "OrenDex Companion",
                        NotificationManager.IMPORTANCE_LOW));
            }
            Notification.Builder builder = Build.VERSION.SDK_INT >= Build.VERSION_CODES.O
                    ? new Notification.Builder(this, "orendex-companion")
                    : new Notification.Builder(this);
            Notification notification = builder
                    .setContentTitle("OrenDex Companion")
                    .setContentText("Server lokal ADB aktif")
                    .setSmallIcon(android.R.drawable.stat_sys_data_bluetooth)
                    .setOngoing(true)
                    .build();
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                startForeground(28741, notification,
                        ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE);
            } else {
                startForeground(28741, notification);
            }
        } catch (RuntimeException ignored) {
            // Fallback background service tetep mlaku yen FGS ditolak ROM.
        }
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        return START_STICKY;
    }

    @Override
    public void onDestroy() {
        running = false;
        try {
            if (serverSocket != null) serverSocket.close();
        } catch (IOException ignored) {
        }
        super.onDestroy();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    private void serve() {
        try {
            serverSocket = new ServerSocket(28741, 16, InetAddress.getByName("127.0.0.1"));
            while (running) {
                Socket socket = serverSocket.accept();
                new Thread(() -> handle(socket)).start();
            }
        } catch (IOException ignored) {
        }
    }

    private void handle(Socket socket) {
        try {
            socket.setSoTimeout(15_000);
        } catch (IOException ignored) {
        }
        try (Socket client = socket;
             BufferedReader reader = new BufferedReader(new InputStreamReader(client.getInputStream(), StandardCharsets.UTF_8));
             OutputStream output = client.getOutputStream()) {
            String request = reader.readLine();
            String method = "GET";
            String path = "/";
            if (request != null) {
                String[] parts = request.split(" ");
                if (parts.length >= 2) {
                    method = parts[0];
                    path = parts[1];
                }
            }
            // Exact allowlisted routes only. Root actions require POST and
            // accept no command or parameter from the network.
            String body;
            int status = 200;
            String statusText = "OK";
            if ("GET".equals(method) && "/health".equals(path)) {
                body = "ok\n";
            } else if ("GET".equals(method) && "/apps".equals(path)) {
                body = appsTsv();
            } else if ("GET".equals(method) && "/notifications".equals(path)) {
                body = notificationsTsv();
            } else if ("GET".equals(method) && "/root/status".equals(path)) {
                body = rootManager.status().toTsv();
            } else if ("POST".equals(method) && "/root/enable".equals(path)) {
                body = rootManager.requestRoot().toTsv();
                cachedApps = null;
            } else if ("POST".equals(method) && path.startsWith("/root/action/")) {
                body = rootAction(path.substring("/root/action/".length()));
            } else {
                status = 404;
                statusText = "Not Found";
                body = "not found\n";
            }
            byte[] bytes = body.getBytes(StandardCharsets.UTF_8);
            String header = "HTTP/1.0 " + status + " " + statusText
                    + "\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: "
                    + bytes.length + "\r\nConnection: close\r\n\r\n";
            output.write(header.getBytes(StandardCharsets.UTF_8));
            output.write(bytes);
            output.flush();
        } catch (IOException ignored) {
        }
    }

    private String rootAction(String name) {
        RootManager.Action action;
        switch (name) {
            case "notification-listener":
                action = RootManager.Action.ENABLE_NOTIFICATION_LISTENER;
                break;
            case "wake":
                action = RootManager.Action.WAKE_DEVICE;
                break;
            case "prepare-files":
                action = RootManager.Action.PREPARE_FILES;
                break;
            case "screenshot":
                action = RootManager.Action.SCREENSHOT;
                break;
            case "restart-companion":
                // Reply first; the fixed root command force-stops this
                // process and starts MainActivity again.
                new Thread(() -> {
                    try {
                        Thread.sleep(500);
                    } catch (InterruptedException ignored) {
                        Thread.currentThread().interrupt();
                    }
                    rootManager.run(RootManager.Action.RESTART_COMPANION);
                }, "orendex-root-restart").start();
                return "1\tRestart companion dijadwalkan\n";
            default:
                return "0\tAksi root tidak dikenal\n";
        }
        RootManager.Result result = rootManager.run(action);
        return (result.ok ? "1" : "0") + "\t"
                + clean(result.ok ? "Berhasil" : result.message) + "\n";
    }

    private String appsTsv() {
        // Ikon saben aplikasi kudu dirender dadi PNG; cache cekak supaya
        // refresh desktop ora mbaleni gawean abot kuwi saben wektu.
        String cached = cachedApps;
        if (cached != null && System.currentTimeMillis() - cachedAppsAt < 20_000) {
            return cached;
        }
        PackageManager manager = getPackageManager();
        Map<String, ResolveInfo> byPackage = new LinkedHashMap<>();
        collectLaunchable(manager, Intent.CATEGORY_LAUNCHER, byPackage);
        collectLaunchable(manager, Intent.CATEGORY_LEANBACK_LAUNCHER, byPackage);

        List<ResolveInfo> resolved = new ArrayList<>(byPackage.values());
        // With explicit root permission, a fixed package-manager query can
        // reveal launchable components hidden by package visibility. Labels
        // and icons still come from PackageManager in this process.
        if (rootManager.isGranted()) {
            RootManager.Result rootApps = rootManager.queryLaunchable();
            if (rootApps.ok) {
                for (String line : rootApps.output.split("\n")) {
                    String component = line.trim();
                    int slash = component.indexOf('/');
                    if (slash <= 0 || slash == component.length() - 1) continue;
                    String packageName = component.substring(0, slash);
                    String activity = component.substring(slash + 1);
                    if (!validComponentPart(packageName) || !validComponentPart(activity)
                            || byPackage.containsKey(packageName)) {
                        continue;
                    }
                    if (activity.startsWith(".")) activity = packageName + activity;
                    try {
                        ApplicationInfo appInfo = manager.getApplicationInfo(
                                packageName, PackageManager.MATCH_ALL);
                        if (!appInfo.enabled) continue;
                        ResolveInfo info = new ResolveInfo();
                        info.activityInfo = manager.getActivityInfo(
                                new ComponentName(packageName, activity), PackageManager.MATCH_ALL);
                        if (info.activityInfo.enabled) {
                            byPackage.put(packageName, info);
                            resolved.add(info);
                        }
                    } catch (PackageManager.NameNotFoundException ignored) {
                    }
                }
            }
        }
        resolved.sort(Comparator.comparing(
                info -> String.valueOf(info.loadLabel(manager)).toLowerCase(Locale.ROOT)));

        StringBuilder result = new StringBuilder();
        for (ResolveInfo info : resolved) {
            String packageName = info.activityInfo.packageName;
            String activity = info.activityInfo.name;
            CharSequence label = info.loadLabel(manager);
            String icon = iconBase64(info.loadIcon(manager));
            result.append(clean(packageName)).append('\t')
                    .append(clean(activity)).append('\t')
                    .append(clean(label == null ? packageName : label.toString())).append('\t')
                    .append(icon).append('\n');
        }
        String body = result.toString();
        cachedApps = body;
        cachedAppsAt = System.currentTimeMillis();
        return body;
    }

    private void collectLaunchable(PackageManager manager, String category,
                                   Map<String, ResolveInfo> byPackage) {
        Intent intent = new Intent(Intent.ACTION_MAIN);
        intent.addCategory(category);
        // MATCH_ALL + QUERY_ALL_PACKAGES: tanpa kuwi aplikasi user ora katon
        // ing Android 11+ amarga package visibility.
        List<ResolveInfo> resolved =
                manager.queryIntentActivities(intent, PackageManager.MATCH_ALL);
        for (ResolveInfo info : resolved) {
            if (info.activityInfo == null || !info.activityInfo.enabled
                    || info.activityInfo.applicationInfo == null
                    || !info.activityInfo.applicationInfo.enabled) {
                continue;
            }
            byPackage.putIfAbsent(info.activityInfo.packageName, info);
        }
    }

    private String notificationsTsv() {
        SimpleDateFormat format = new SimpleDateFormat("HH:mm", Locale.getDefault());
        StringBuilder result = new StringBuilder();
        for (NotificationStore.Item item : NotificationStore.snapshot()) {
            result.append(clean(item.packageName)).append('\t')
                    .append(clean(item.title)).append('\t')
                    .append(clean(item.text)).append('\t')
                    .append(format.format(new Date(item.time))).append('\n');
        }
        return result.toString();
    }

    private String iconBase64(Drawable drawable) {
        try {
            Bitmap bitmap;
            if (drawable instanceof BitmapDrawable && ((BitmapDrawable) drawable).getBitmap() != null) {
                bitmap = Bitmap.createScaledBitmap(((BitmapDrawable) drawable).getBitmap(), 96, 96, true);
            } else {
                bitmap = Bitmap.createBitmap(96, 96, Bitmap.Config.ARGB_8888);
                Canvas canvas = new Canvas(bitmap);
                drawable.setBounds(0, 0, canvas.getWidth(), canvas.getHeight());
                drawable.draw(canvas);
            }
            ByteArrayOutputStream stream = new ByteArrayOutputStream();
            bitmap.compress(Bitmap.CompressFormat.PNG, 100, stream);
            return Base64.encodeToString(stream.toByteArray(), Base64.NO_WRAP);
        } catch (RuntimeException error) {
            return "";
        }
    }

    private boolean validComponentPart(String value) {
        return value != null && value.matches("[A-Za-z0-9_.$]+");
    }

    private String clean(String value) {
        return value == null ? "" : value.replace('\t', ' ').replace('\n', ' ').replace('\r', ' ').trim();
    }
}
