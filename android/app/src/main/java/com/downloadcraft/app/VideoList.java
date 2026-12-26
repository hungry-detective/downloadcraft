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
        boolean unread;  // a web page, an address that answers nothing, or a list of pictures
        boolean thin;    // a long stream of so few bytes that it can hardly be a video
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
                if (!f.variant && !f.unread && !f.thin && f.seconds >= LONG) whole = true;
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
        // length counts for more than an unknown one. A thin one only when
        // there is no other.
        T full = null;
        for (T f : out) if (f.stream && !f.thin && f.seconds >= LONG && full == null) full = f;
        for (T f : out) if (f.stream && f.seconds <= 0 && f.master && full == null) full = f;
        boolean file = false;
        for (T f : out) if (!f.stream && !f.audio && f.seconds >= LONG) file = true;
        if (file) out.removeIf(f -> f.thin);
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

    /** What a piece of a stream is, from its first bytes. */
    static final int VIDEO = 0, PICTURE = 1, TEXT = 2;

    /**
     * Players also load lists as long as the film whose pieces are the small
     * pictures of the time line, or its subtitles. Some sites put a tiny
     * picture in front of real pieces: those have the video further in.
     */
    static int pieceKind(byte[] b, int n) {
        if (n < 12) return VIDEO;
        int c = b[0] & 255, d = b[1] & 255, e = b[2] & 255;
        boolean picture = c == 0x89 && d == 'P' && e == 'N' || c == 0xFF && d == 0xD8 && e == 0xFF || c == 'G' && d == 'I' && e == 'F'
                || c == 'B' && d == 'M' || c == 'R' && d == 'I' && e == 'F' && b[8] == 'W' && b[9] == 'E'
                || b[4] == 'f' && b[5] == 't' && b[6] == 'y' && b[7] == 'p' && b[8] == 'a' && b[9] == 'v' && b[10] == 'i';
        if (!picture) {
            int at = c == 0xEF && d == 0xBB && e == 0xBF ? 3 : 0;
            return n >= at + 6 && b[at] == 'W' && b[at + 1] == 'E' && b[at + 2] == 'B' && b[at + 3] == 'V' && b[at + 4] == 'T' && b[at + 5] == 'T' ? TEXT : VIDEO;
        }
        for (int i = 4; i + 8 <= n; i++) {
            if (b[i] == 0x47 && i + 376 < n && b[i + 188] == 0x47 && b[i + 376] == 0x47) return VIDEO;
            if (b[i + 4] == 'm' && b[i + 5] == 'o' && b[i + 6] == 'o' && b[i + 7] == 'f' || b[i + 4] == 's' && b[i + 5] == 't' && b[i + 6] == 'y' && b[i + 7] == 'p') return VIDEO;
        }
        return PICTURE;
    }

    /** Pieces of {@code bytes} on average for {@code seconds} each: under 20 kbit/s there is no video, and hardly sound. */
    static boolean thin(double bytes, double seconds) {
        return bytes > 0 && seconds > 0 && bytes / seconds < 2500;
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
