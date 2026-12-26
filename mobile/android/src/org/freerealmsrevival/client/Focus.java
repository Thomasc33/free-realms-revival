package org.freerealmsrevival.client;

import android.content.Context;
import android.media.AudioAttributes;
import android.media.AudioFocusRequest;
import android.media.AudioManager;

/**
 * The game among the other sounds of the phone. It never stops another app's music: while there is some,
 * the game's own is silent and its effects go on. A call silences all of it. That headphones were pulled
 * out is noticed in `sound/src/output.rs`.
 */
final class Focus implements AudioManager.OnAudioFocusChangeListener {
    private final AudioManager audio;
    private final AudioFocusRequest request;

    Focus(Context app) {
        audio = (AudioManager) app.getSystemService(Context.AUDIO_SERVICE);
        var game = new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_GAME)
                .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC).build();
        request = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN).setAudioAttributes(game)
                .setAcceptsDelayedFocusGain(true).setOnAudioFocusChangeListener(this).build();
    }

    /** Before the game's own sound begins. (R) Music that starts or ends later is noticed the next time. */
    void enter() {
        if (audio.isMusicActive()) {
            Native.focus(true, false);
            return;
        }
        // Not granted: there is a call. It is granted later, by itself.
        boolean granted = audio.requestAudioFocus(request) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED;
        Native.focus(false, !granted);
    }

    void leave() {
        audio.abandonAudioFocusRequest(request);
    }

    @Override
    public void onAudioFocusChange(int change) {
        switch (change) {
            case AudioManager.AUDIOFOCUS_GAIN -> Native.focus(false, false);
            // Somebody else's music has begun.
            case AudioManager.AUDIOFOCUS_LOSS -> Native.focus(true, false);
            case AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> Native.focus(false, true);
            // Android itself turns the game down for a moment.
            default -> {}
        }
    }
}
