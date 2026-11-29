package com.juancorporation.exclaimdownload

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.os.Build
import android.support.v4.media.MediaMetadataCompat
import android.support.v4.media.session.MediaSessionCompat
import android.support.v4.media.session.PlaybackStateCompat
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import androidx.media.app.NotificationCompat.MediaStyle

class MediaNotificationManager(
    private val activity: MainActivity,
    private val onRemoteCommand: (String) -> Unit,
) {
    companion object {
        const val CHANNEL_ID = "exclaim_playback"
        const val NOTIFICATION_ID = 4200
        private const val ACTION_PREV = "com.juancorporation.exclaimdownload.ACTION_MEDIA_PREV"
        private const val ACTION_PLAY_PAUSE = "com.juancorporation.exclaimdownload.ACTION_MEDIA_PLAY_PAUSE"
        private const val ACTION_NEXT = "com.juancorporation.exclaimdownload.ACTION_MEDIA_NEXT"
    }

    private val mediaSession = MediaSessionCompat(activity, "!DownloadPlayer")
    private val notificationManager = NotificationManagerCompat.from(activity)
    private var receiverRegistered = false
    private var lastArtPath: String = ""
    private var lastArtBitmap: Bitmap? = null

    private val actionReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            when (intent?.action) {
                ACTION_PREV -> onRemoteCommand("prev")
                ACTION_PLAY_PAUSE -> onRemoteCommand("toggle")
                ACTION_NEXT -> onRemoteCommand("next")
            }
        }
    }

    init {
        createChannelIfNeeded()
        mediaSession.setCallback(object : MediaSessionCompat.Callback() {
            override fun onPlay() = onRemoteCommand("play")
            override fun onPause() = onRemoteCommand("pause")
            override fun onSkipToNext() = onRemoteCommand("next")
            override fun onSkipToPrevious() = onRemoteCommand("prev")
        })
        mediaSession.isActive = true

        val filter = IntentFilter().apply {
            addAction(ACTION_PREV)
            addAction(ACTION_PLAY_PAUSE)
            addAction(ACTION_NEXT)
        }
        ContextCompat.registerReceiver(
            activity,
            actionReceiver,
            filter,
            ContextCompat.RECEIVER_NOT_EXPORTED,
        )
        receiverRegistered = true
    }

    fun updateNotification(
        title: String,
        artist: String,
        album: String,
        isPlaying: Boolean,
        trackPath: String,
    ) {
        val artwork = resolveArtwork(trackPath)
        val metaBuilder = MediaMetadataCompat.Builder()
            .putString(MediaMetadataCompat.METADATA_KEY_TITLE, title.ifBlank { "!Download" })
            .putString(MediaMetadataCompat.METADATA_KEY_ARTIST, artist.ifBlank { "Juan Corporation" })
            .putString(MediaMetadataCompat.METADATA_KEY_ALBUM, album)
        if (artwork != null) {
            metaBuilder.putBitmap(MediaMetadataCompat.METADATA_KEY_ALBUM_ART, artwork)
        }
        mediaSession.setMetadata(metaBuilder.build())

        val stateCode = if (isPlaying) PlaybackStateCompat.STATE_PLAYING else PlaybackStateCompat.STATE_PAUSED
        val actions = PlaybackStateCompat.ACTION_PLAY or
            PlaybackStateCompat.ACTION_PAUSE or
            PlaybackStateCompat.ACTION_PLAY_PAUSE or
            PlaybackStateCompat.ACTION_SKIP_TO_NEXT or
            PlaybackStateCompat.ACTION_SKIP_TO_PREVIOUS
        mediaSession.setPlaybackState(
            PlaybackStateCompat.Builder()
                .setActions(actions)
                .setState(stateCode, PlaybackStateCompat.PLAYBACK_POSITION_UNKNOWN, if (isPlaying) 1f else 0f)
                .build(),
        )

        val openIntent = Intent(activity, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP
        }
        val contentPending = PendingIntent.getActivity(
            activity,
            0,
            openIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )

        val prevPending = actionPendingIntent(ACTION_PREV, 1)
        val togglePending = actionPendingIntent(ACTION_PLAY_PAUSE, 2)
        val nextPending = actionPendingIntent(ACTION_NEXT, 3)

        val builder = NotificationCompat.Builder(activity, CHANNEL_ID)
            .setSmallIcon(android.R.drawable.ic_media_play)
            .setContentTitle(title.ifBlank { "!Download" })
            .setContentText(listOf(artist, album).filter { it.isNotBlank() }.joinToString(" · ").ifBlank { "!Download Reproductor" })
            .setContentIntent(contentPending)
            .setOngoing(isPlaying)
            .setOnlyAlertOnce(true)
            .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
            .addAction(android.R.drawable.ic_media_previous, "Anterior", prevPending)
            .addAction(
                if (isPlaying) android.R.drawable.ic_media_pause else android.R.drawable.ic_media_play,
                if (isPlaying) "Pausa" else "Reproducir",
                togglePending,
            )
            .addAction(android.R.drawable.ic_media_next, "Siguiente", nextPending)
            .setStyle(
                MediaStyle()
                    .setMediaSession(mediaSession.sessionToken)
                    .setShowActionsInCompactView(0, 1, 2),
            )
        if (artwork != null) {
            builder.setLargeIcon(artwork)
        }

        runCatching {
            notificationManager.notify(NOTIFICATION_ID, builder.build())
        }
    }

    fun clear() {
        runCatching { notificationManager.cancel(NOTIFICATION_ID) }
    }

    fun release() {
        clear()
        if (receiverRegistered) {
            runCatching { activity.unregisterReceiver(actionReceiver) }
            receiverRegistered = false
        }
        mediaSession.isActive = false
        mediaSession.release()
    }

    private fun actionPendingIntent(action: String, reqCode: Int): PendingIntent {
        val intent = Intent(action).setPackage(activity.packageName)
        return PendingIntent.getBroadcast(
            activity,
            reqCode,
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
    }

    private fun resolveArtwork(trackPath: String): Bitmap? {
        if (trackPath.isBlank()) return null
        if (trackPath == lastArtPath && lastArtBitmap != null) return lastArtBitmap
        lastArtPath = trackPath
        val bytes = runCatching { DownloadApp.instance.localServer.library.extractCoverBytes(trackPath)?.first }.getOrNull()
        lastArtBitmap = bytes?.let { runCatching { BitmapFactory.decodeByteArray(it, 0, it.size) }.getOrNull() }
        return lastArtBitmap
    }

    private fun createChannelIfNeeded() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val nm = activity.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        val channel = NotificationChannel(
            CHANNEL_ID,
            "Reproducción multimedia",
            NotificationManager.IMPORTANCE_LOW,
        ).apply {
            description = "Controles en notificaciones y pantalla de bloqueo para !Download"
            setShowBadge(false)
        }
        nm.createNotificationChannel(channel)
    }
}
