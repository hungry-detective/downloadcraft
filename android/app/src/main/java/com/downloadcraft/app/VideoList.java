package com.downloadcraft.app;

import java.util.ArrayList;
import java.util.List;

/**
 * Which of the videos a page showed are listed: one for the video itself, as
 * in the browser extension (planStreams and isPreview in its popup.js). No
 * Android classes, so that it can be checked on a computer.
 */
final class VideoList {
    /** What is known of one: 0 or -1 where nothing is. */
    static class Item {
        String url = "";
        boolean stream, master, audio;
        boolean variant; // a quality of a stream that is listed too
        boolean part;    // fetched by the page's own code: a whole file or a piece
        boolean unread;  // a web page, or an address that answers nothing
        volatile boolean read; // looked at, whatever came of it
        double seconds;
        long bytes = -1;
    }

    private static final int SHORT = 45, LONG = 120;

    /**
     * Enough is known to show the list, {@code waited} milliseconds after it
     * was asked for: everything is read, or the video itself is and the rest
     * had a moment. One address that never answers holds nothing up.
     */
    static boolean enough(List<? extends Item> all, long waited) {
        boolean every = true, stream = false, whole = false;
        for (Item f : all) {
            if (f.read) {
                if (!f.variant && !f.unread && f.seconds >= LONG) whole = true;
                continue;
            }
            every = false;
            if (f.stream && !f.variant) stream = true;
        }
        if (every) return true;
        if (whole) return waited >= (stream ? 1500 : 500);
        return waited >= (stream ? 20000 : 3000);
    }

    /** {@code all}: newest first; {@code player}: how long the video playing is (0: not known). */
    static <T extends Item> List<T> shown(List<T> all, double player) {
        List<T> out = new ArrayList<>();
        for (T f : all) if (!f.variant && !f.unread) out.add(f);

        // Streams: a clip under 45 s goes when a long one, or one of unknown
        // length, is there.
        boolean longStream = false;
        for (T f : out) if (f.stream && (f.seconds >= LONG || f.seconds <= 0)) longStream = true;
        if (longStream) out.removeIf(f -> f.stream && f.seconds > 0 && f.seconds < SHORT);
        // Several whole videos: the newest is what plays now, and a known
        // length counts for more than an unknown one.
        T full = null;
        for (T f : out) if (f.stream && f.seconds >= LONG && full == null) full = f;
        for (T f : out) if (f.stream && f.seconds <= 0 && f.master && full == null) full = f;
        final T best = full;
        if (best != null) out.removeIf(f -> f.stream && f != best && (f.seconds >= LONG || f.seconds <= 0));

        // Files: previews, and what is far from the video that plays.
        boolean longThere = player >= LONG;
        for (T f : out) if (f.seconds >= LONG) longThere = true;
        final boolean lng = longThere;
        List<T> kept = new ArrayList<>();
        for (T f : out) if (f.stream || !preview(f, player, lng)) kept.add(f);

        // What the page's code fetched: only when there is nothing else, and
        // then the largest.
        boolean sure = false;
        T largest = null;
        for (T f : kept) {
            if (!f.part) sure = true;
            else if (f.bytes >= (3 << 20) && (largest == null || f.bytes > largest.bytes)) largest = f;
        }
        final T one = sure ? null : largest;
        kept.removeIf(f -> f.part && f != one);
        return kept;
    }

    private static boolean preview(Item f, double player, boolean longThere) {
        if (f.bytes >= 0 && f.bytes < 512 * 1024) return true;
        String path = f.url.split("[?#]", 2)[0].toLowerCase(java.util.Locale.ROOT);
        if (path.matches(".*/(gifs?|previews?|thumbs?|teasers?|webm_?previews?)/.*")) return true;
        if (!longThere || f.audio) return false;
        if (f.seconds > 0 && f.seconds < SHORT) return true;
        if (player < LONG) return false;
        if (f.seconds > 0 && Math.abs(f.seconds - player) > player * 0.25) return true;
        return f.bytes > 0 && f.bytes / player < 40000;
    }
}
