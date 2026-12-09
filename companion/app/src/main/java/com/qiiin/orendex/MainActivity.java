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

        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setGravity(Gravity.CENTER);
        int padding = (int) (24 * getResources().getDisplayMetrics().density);
        root.setPadding(padding, padding, padding, padding);

        TextView title = new TextView(this);
        title.setText("OrenDex Companion");
        title.setTextSize(28);
        title.setGravity(Gravity.CENTER);
        root.addView(title);

        TextView info = new TextView(this);
        info.setText("Server lokal berjalan di 127.0.0.1:27183.\n\nBeri akses notifikasi agar panel notifikasi OrenDex di laptop dapat membaca notifikasi aktif. Data hanya dikirim lewat ADB forward lokal.");
        info.setTextSize(17);
        info.setGravity(Gravity.CENTER);
        root.addView(info);

        Button access = new Button(this);
        access.setText("Buka akses notifikasi");
        access.setOnClickListener(view -> startActivity(new Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS)));
        root.addView(access);

        Button restart = new Button(this);
        restart.setText("Mulai ulang server");
        restart.setOnClickListener(view -> {
            stopService(new Intent(this, CompanionService.class));
            startService(new Intent(this, CompanionService.class));
        });
        root.addView(restart);

        setContentView(root);
    }
}
