package com.qiiin.orendex;

import java.util.ArrayList;
import java.util.List;

final class NotificationStore {
    static final class Item {
        final String key;
        final String packageName;
        final String title;
        final String text;
        final long time;

        Item(String key, String packageName, String title, String text, long time) {
            this.key = key;
            this.packageName = packageName;
            this.title = title;
            this.text = text;
            this.time = time;
        }
    }

    private static final List<Item> ITEMS = new ArrayList<>();

    private NotificationStore() {}

    static synchronized void put(Item item) {
        ITEMS.removeIf(existing -> existing.key.equals(item.key));
        ITEMS.add(0, item);
        while (ITEMS.size() > 100) {
            ITEMS.remove(ITEMS.size() - 1);
        }
    }

    static synchronized void remove(String key) {
        ITEMS.removeIf(existing -> existing.key.equals(key));
    }

    static synchronized List<Item> snapshot() {
        return new ArrayList<>(ITEMS);
    }
}
