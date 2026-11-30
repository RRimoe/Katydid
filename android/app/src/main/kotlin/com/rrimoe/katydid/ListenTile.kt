package com.rrimoe.katydid

import android.app.PendingIntent
import android.content.ComponentName
import android.content.Context
import android.graphics.drawable.Icon
import android.os.Build
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import katydid.Strings.L

class ListenTile : TileService() {
    private val tick = object : Runnable {
        override fun run() { update(); if (katydid.listen.listening) katydid.main.postDelayed(this, 1000) }
    }

    override fun onStartListening() { visible = this; katydid.main.removeCallbacks(tick); katydid.main.post(tick) }

    override fun onStopListening() { if (visible === this) visible = null; katydid.main.removeCallbacks(tick) }

    override fun onClick() {
        val app = katydid
        if (app.listen.listening) { app.stopListening { update() }; return }
        val intent = app.startIntent(this, app.settings.source) ?: return
        if (Build.VERSION.SDK_INT >= 34) {
            startActivityAndCollapse(PendingIntent.getActivity(this, 3, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT))
        } else {
            @Suppress("DEPRECATION")
            startActivityAndCollapse(intent)
        }
    }

    private fun update() {
        val tile = qsTile ?: return
        val app = katydid
        val listening = app.listen.listening
        tile.state = if (listening) Tile.STATE_ACTIVE else Tile.STATE_INACTIVE
        tile.label = L("Katydid")
        tile.subtitle = when {
            listening -> NotesViews.status(app)
            app.settings.source == "mic" -> L("面对面")
            else -> L("手机里的声音")
        }
        tile.contentDescription = if (listening) L("结束") else L("开始听")
        tile.icon = Icon.createWithResource(this, R.drawable.ic_notification)
        tile.updateTile()
    }

    companion object {
        @Volatile private var visible: ListenTile? = null

        fun refresh(context: Context) {
            visible?.let { it.katydid.main.post(it.tick); return }
            try { requestListeningState(context, ComponentName(context, ListenTile::class.java)) } catch (_: Exception) {}
        }
    }
}
