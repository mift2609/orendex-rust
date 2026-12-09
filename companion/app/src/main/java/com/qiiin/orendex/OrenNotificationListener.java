package com.qiiin.orendex;

import android.app.Notification;
import android.os.Bundle;
import android.service.notification.NotificationListenerService;
import android.service.notification.StatusBarNotification;

public class OrenNotificationListener extends NotificationListenerService {
    @Override
    public void onListenerConnected() {
        try {
            StatusBarNotification[] active = getActiveNotifications();
            if (active != null) {
                for (StatusBarNotification item : active) {
                    save(item);
                }
            }
        } catch (SecurityException ignored) {
        }
    }

    @Override
    public void onNotificationPosted(StatusBarNotification item) {
        save(item);
    }

    @Override
    public void onNotificationRemoved(StatusBarNotification item) {
        NotificationStore.remove(item.getKey());
    }

    private void save(StatusBarNotification item) {
        Notification notification = item.getNotification();
        Bundle extras = notification.extras;
        CharSequence title = extras.getCharSequence(Notification.EXTRA_TITLE);
        CharSequence text = extras.getCharSequence(Notification.EXTRA_BIG_TEXT);
        if (text == null) {
            text = extras.getCharSequence(Notification.EXTRA_TEXT);
        }
        NotificationStore.put(new NotificationStore.Item(
                item.getKey(),
                item.getPackageName(),
                title == null ? item.getPackageName() : title.toString(),
                text == null ? "" : text.toString(),
                item.getPostTime()
        ));
    }
}
