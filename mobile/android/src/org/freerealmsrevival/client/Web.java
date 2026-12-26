package org.freerealmsrevival.client;

import android.content.Context;
import android.net.ConnectivityManager;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.util.Log;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;

/**
 * One GET through the system's HTTPS, for `fetch/src/android.rs`, which decides where to go and checks
 * all that comes. Nothing about the player goes out: no cookies, no language, no name of the device.
 * No method throws.
 */
final class Web {
    /** Why there is no answer. The same numbers are in `android.rs`. */
    static final int OFFLINE = -1, NOT_ALLOWED = -2, HOST = -3;

    /** (R) Silence this long is a lost connection, in milliseconds. */
    private static final int SILENCE = 20_000;

    private static final Set<Web> RUNNING = ConcurrentHashMap.newKeySet();
    private static ConnectivityManager networks;
    private static Network last;

    private final String url, agent;
    private final long from;
    private final boolean mobileData;
    private HttpURLConnection connection;
    private InputStream body;
    private boolean ended, finished;

    Web(String url, String agent, long from, boolean mobileData) {
        this.url = url;
        this.agent = agent;
        this.from = from;
        this.mobileData = mobileData;
        RUNNING.add(this);
    }

    static synchronized void start(Context app) {
        if (networks == null) networks = (ConnectivityManager) app.getSystemService(Context.CONNECTIVITY_SERVICE);
    }

    /**
     * What stands in the way: nothing (0), {@link #OFFLINE}, or {@link #NOT_ALLOWED} on a network that may
     * cost money, such as mobile data or a phone's hotspot.
     */
    static int trouble(boolean mobileData) {
        return trouble(networks.getActiveNetwork(), mobileData);
    }

    private static int trouble(Network now, boolean mobileData) {
        NetworkCapabilities can = now == null ? null : networks.getNetworkCapabilities(now);
        if (can == null || !can.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)) return OFFLINE;
        return mobileData || can.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED) ? 0 : NOT_ALLOWED;
    }

    /** The network of now. The same object as long as it is the same, because it keeps its open connections. */
    private static synchronized Network network() {
        Network now = networks.getActiveNetwork();
        if (now == null) return null;
        if (!now.equals(last)) last = now;
        return last;
    }

    /** Ask, and wait for the status. */
    int head() {
        try {
            // The connection is bound to the network that was looked at, so it never moves to mobile data.
            Network network = network();
            int trouble = trouble(network, mobileData);
            if (trouble != 0) return trouble;
            URL at = new URL(url);
            // Without HTTPS it is a test's server on this device (`fetch/src/net.rs`), which is on no network.
            var connection = (HttpURLConnection) (url.startsWith("https:") ? network.openConnection(at) : at.openConnection());
            synchronized (this) {
                if (ended) return HOST;
                this.connection = connection;
            }
            connection.setInstanceFollowRedirects(false);
            connection.setUseCaches(false);
            connection.setConnectTimeout(SILENCE);
            connection.setReadTimeout(SILENCE);
            connection.setRequestProperty("User-Agent", agent);
            connection.setRequestProperty("Accept-Encoding", "identity");
            if (from > 0) connection.setRequestProperty("Range", "bytes=" + from + "-");
            int status = connection.getResponseCode();
            return status > 0 ? status : HOST;
        } catch (IOException | RuntimeException e) {
            return lost(e);
        }
    }

    String header(String name) {
        return connection.getHeaderField(name);
    }

    /** The next bytes, at least one; 0 at the end. */
    int read(byte[] into) {
        try {
            if (body == null) body = connection.getInputStream();
            int read = body.read(into);
            finished = read < 0;
            return Math.max(read, 0);
        } catch (IOException | RuntimeException e) {
            return lost(e);
        }
    }

    private int lost(Exception why) {
        synchronized (this) {
            if (ended) return HOST;
        }
        // The kind only: the words have addresses in them.
        Log.w("FreeRealms", "download: " + why.getClass().getSimpleName());
        // The connection may have gone with the network.
        int trouble = trouble(mobileData);
        return trouble != 0 ? trouble : HOST;
    }

    void close() {
        RUNNING.remove(this);
        HttpURLConnection connection;
        synchronized (this) {
            ended = true;
            connection = this.connection;
        }
        try {
            // One that was read to its end is used again. Another one is cut off.
            if (finished) body.close();
            else if (connection != null) connection.disconnect();
        } catch (IOException | RuntimeException e) {
            connection.disconnect();
        }
    }

    /** Cut off everything that runs, so that a read which waits for the host returns now. */
    static void stopAll() {
        new Thread(() -> {
            for (Web web : RUNNING) {
                HttpURLConnection connection;
                synchronized (web) {
                    web.ended = true;
                    connection = web.connection;
                }
                try {
                    if (connection != null) connection.disconnect();
                } catch (RuntimeException e) {
                    Log.w("FreeRealms", "download: " + e.getClass().getSimpleName());
                }
            }
        }, "stop").start();
    }

    /** Bytes that can be written now. */
    static long freeSpace(String folder) {
        return new File(folder).getUsableSpace();
    }

    /**
     * Send the app's connections over the home network, where the PC is: a phone whose Wi-Fi has no internet
     * uses mobile data otherwise. Off again with {@link #anywhere}.
     */
    @SuppressWarnings("deprecation") // The new way only tells later what is there now.
    static void home() {
        NetworkCapabilities now = networks.getNetworkCapabilities(networks.getActiveNetwork());
        if (now != null && !now.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)) return;
        for (Network network : networks.getAllNetworks()) {
            NetworkCapabilities can = networks.getNetworkCapabilities(network);
            if (can != null && (can.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)
                    || can.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET))) {
                networks.bindProcessToNetwork(network);
                return;
            }
        }
    }

    static void anywhere() {
        networks.bindProcessToNetwork(null);
    }
}
