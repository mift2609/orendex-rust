package com.qiiin.orendex;

import android.app.Service;
import android.content.Intent;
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

    @Override
    public void onCreate() {
        super.onCreate();
        running = true;
        thread = new Thread(this::serve, "orendex-companion-server");
        thread.start();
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
        try (Socket client = socket;
             BufferedReader reader = new BufferedReader(new InputStreamReader(client.getInputStream(), StandardCharsets.UTF_8));
             OutputStream output = client.getOutputStream()) {
            String request = reader.readLine();
            String path = "/";
            if (request != null) {
                String[] parts = request.split(" ");
                if (parts.length >= 2) path = parts[1];
            }
            String body;
            if ("/health".equals(path)) {
                body = "ok\n";
            } else if ("/apps".equals(path)) {
                body = appsTsv();
            } else if ("/notifications".equals(path)) {
                body = notificationsTsv();
            } else {
                body = "not found\n";
            }
            byte[] bytes = body.getBytes(StandardCharsets.UTF_8);
            String header = "HTTP/1.0 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: "
                    + bytes.length + "\r\nConnection: close\r\n\r\n";
            output.write(header.getBytes(StandardCharsets.UTF_8));
            output.write(bytes);
            output.flush();
        } catch (IOException ignored) {
        }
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

    private String clean(String value) {
        return value == null ? "" : value.replace('\t', ' ').replace('\n', ' ').replace('\r', ' ').trim();
    }
}
