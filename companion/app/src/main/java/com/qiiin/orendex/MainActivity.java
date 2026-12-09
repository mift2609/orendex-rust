package com.qiiin.orendex;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.provider.Settings;
import android.view.Gravity;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.TextView;

public class MainActivity extends Activity {
    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        startService(new Intent(this, CompanionService.class));

        LinearLayout layout = new LinearLayout(this);
        layout.setOrientation(LinearLayout.VERTICAL);
        layout.setGravity(Gravity.CENTER);
        int padding = (int) (24 * getResources().getDisplayMetrics().density);
        layout.setPadding(padding, padding, padding, padding);

        TextView title = new TextView(this);
        title.setText("OrenDex Companion");
        title.setTextSize(28);
        title.setGravity(Gravity.CENTER);
        layout.addView(title);

        TextView info = new TextView(this);
        info.setText("Server lokal berjalan di 127.0.0.1:28741.\n\nBeri akses notifikasi agar panel notifikasi OrenDex di laptop dapat membaca notifikasi aktif. Data hanya dikirim lewat ADB forward lokal.");
        info.setTextSize(17);
        info.setGravity(Gravity.CENTER);
        layout.addView(info);

        TextView rootStatus = new TextView(this);
        RootManager rootManager = new RootManager(this);
        rootStatus.setText("Root: " + rootManager.status().message);
        rootStatus.setTextSize(16);
        rootStatus.setGravity(Gravity.CENTER);
        layout.addView(rootStatus);

        Button rootButton = new Button(this);
        rootButton.setText("Aktifkan / cek root (opsional)");
        rootButton.setOnClickListener(view -> {
            rootButton.setEnabled(false);
            rootStatus.setText("Root: menunggu izin Magisk...");
            new Thread(() -> {
                RootManager.Status status = rootManager.requestRoot();
                if (status.granted) {
                    rootManager.run(RootManager.Action.ENABLE_NOTIFICATION_LISTENER);
                    rootManager.run(RootManager.Action.PREPARE_FILES);
                }
                runOnUiThread(() -> {
                    rootStatus.setText("Root: " + status.message);
                    rootButton.setEnabled(true);
                });
            }, "orendex-root-ui").start();
        });
        layout.addView(rootButton);

        Button access = new Button(this);
        access.setText("Buka akses notifikasi");
        access.setOnClickListener(view -> startActivity(new Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS)));
        layout.addView(access);

        Button restart = new Button(this);
        restart.setText("Mulai ulang server");
        restart.setOnClickListener(view -> {
            stopService(new Intent(this, CompanionService.class));
            startService(new Intent(this, CompanionService.class));
        });
        layout.addView(restart);

        setContentView(layout);
    }
}
