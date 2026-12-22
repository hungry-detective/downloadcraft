package com.downloadcraft.app;

import java.util.HashSet;
import java.util.Set;

/**
 * The browser's ad and tracker blocker: requests a page makes to these
 * hosts (or any of their subdomains) are answered empty. A short list of
 * the biggest ad networks and trackers, written for this app: it blocks
 * most ads on most sites at no cost per request (one hash lookup per
 * label of the host).
 */
final class AdHosts {
    private AdHosts() {}

    private static final Set<String> HOSTS = new HashSet<>();

    static {
        String[] list = {
            // Google's ad and analytics hosts
            "doubleclick.net", "googlesyndication.com", "googleadservices.com", "google-analytics.com",
            "googletagmanager.com", "googletagservices.com", "adservice.google.com", "pagead2.googlesyndication.com",
            "imasdk.googleapis.com", "app-measurement.com", "2mdn.net", "admob.com",
            // Big ad networks and exchanges
            "adnxs.com", "adsrvr.org", "amazon-adsystem.com", "criteo.com", "criteo.net", "taboola.com",
            "outbrain.com", "pubmatic.com", "rubiconproject.com", "openx.net", "casalemedia.com", "smartadserver.com",
            "advertising.com", "adform.net", "adcolony.com", "applovin.com", "unityads.unity3d.com", "moatads.com",
            "media.net", "yieldmo.com", "sharethrough.com", "teads.tv", "33across.com", "bidswitch.net",
            "contextweb.com", "indexww.com", "lijit.com", "sovrn.com", "triplelift.com", "gumgum.com",
            "propellerads.com", "popads.net", "popcash.net", "adsterra.com", "exoclick.com", "juicyads.com",
            "trafficjunky.net", "mgid.com", "revcontent.com", "zedo.com", "adroll.com", "quantserve.com",
            "serving-sys.com", "adsafeprotected.com", "doubleverify.com", "innovid.com", "spotxchange.com",
            "springserve.com", "onclickads.net", "hilltopads.net", "a-ads.com", "coinzilla.com", "bidvertiser.com",
            // Trackers and analytics
            "scorecardresearch.com", "hotjar.com", "mixpanel.com", "segment.io", "segment.com", "amplitude.com",
            "branch.io", "appsflyer.com", "adjust.com", "kochava.com", "chartbeat.com", "chartbeat.net",
            "newrelic.com", "nr-data.net", "clarity.ms", "mouseflow.com", "crazyegg.com", "optimizely.com",
            "bluekai.com", "krxd.net", "demdex.net", "omtrdc.net", "everesttech.net", "rlcdn.com", "agkn.com",
            "tapad.com", "addthis.com", "sharethis.com", "pixel.facebook.com", "an.facebook.com",
            "analytics.twitter.com", "ads-twitter.com", "ads.linkedin.com", "bat.bing.com", "analytics.tiktok.com",
            "ads.yahoo.com", "analytics.yahoo.com", "yandex.ru/ads", "mc.yandex.ru", "adfox.ru", "statcounter.com",
            "histats.com", "cloudflareinsights.com", "fullstory.com", "smartlook.com", "luckyorange.com",
        };
        for (String h : list) HOSTS.add(h);
    }

    /** The host or one of its parent domains is on the list. */
    static boolean blocked(String host) {
        if (host == null || host.isEmpty()) return false;
        // uBlock Origin's own lists (FilterLists), then this short list.
        if (FilterLists.blocked(host)) return true;
        String h = host.toLowerCase();
        while (true) {
            if (HOSTS.contains(h)) return true;
            int dot = h.indexOf('.');
            if (dot < 0 || h.indexOf('.', dot + 1) < 0) return false;
            h = h.substring(dot + 1);
        }
    }
}
