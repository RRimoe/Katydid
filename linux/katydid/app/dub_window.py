from __future__ import annotations

import os
import threading

from gi.repository import Gdk, Gio, GLib, Gtk, Pango

from ..core import dubbing
from ..core.folder_export import short_path
from ..core.strings import L, LF
from ..core.support import Log
from . import ui
from .settings_window import choice


def default_folder() -> str:
    videos = GLib.get_user_special_dir(GLib.UserDirectory.DIRECTORY_VIDEOS)
    if not videos or os.path.normpath(videos) == os.path.normpath(os.path.expanduser("~")):
        videos = os.path.join(os.path.expanduser("~"), "Videos")
    return os.path.join(videos, "Katydid")


class DubWindow(Gtk.Window):
    def __init__(self, app):
        super().__init__(title=L("给视频配音") + " · " + L("Katydid"))
        self.app = app
        s = app.settings
        self.target = s.dubTarget if s.dubTarget in dubbing.TARGETS else dubbing.target_for(s.target_code)
        self.quality = s.dubQuality if s.dubQuality in dubbing.QUALITIES else "balanced"
        self.format = s.dubFormat if s.dubFormat in dubbing.FORMATS else "mp4"
        self.folder = s.dubFolder or default_folder()
        self._shown = None
        self._progress = {}
        self.set_default_size(680, 720)
        self.set_size_request(600, 420)
        self.set_position(Gtk.WindowPosition.CENTER)
        bar = Gtk.HeaderBar()
        bar.set_show_close_button(True)
        bar.set_custom_title(ui.text(L("给视频配音"), 13, "ink", bold=True, wrap=False))
        ui.classes(bar, "katydid")
        self.set_titlebar(bar)
        ui.classes(self, "ground")
        self.jobs = ui.vbox(10)
        page = ui.vbox(16, self._head(), self._form(), self.jobs)
        ui.pad(page, 24, 28, 28)
        scroll = Gtk.ScrolledWindow()
        scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        scroll.add(page)
        self.add(scroll)
        self.drag_dest_set(Gtk.DestDefaults.ALL, [], Gdk.DragAction.COPY)
        self.drag_dest_add_uri_targets()
        self.drag_dest_add_text_targets()
        self.connect("drag-data-received", self._dropped)
        self.connect("key-press-event", self._key)
        self.connect("delete-event", lambda *_: self.hide() or True)
        self.refresh()

    def _head(self) -> Gtk.Widget:
        return ui.vbox(6, ui.text(L("给视频配音"), 22, "heading", bold=True),
                       ui.text(L("Katydid 会翻译台词，用每个人原来的嗓音说出来，保留配乐和音效。全部在这台电脑上完成。"), 13, "secondary", width_chars=60))

    def _form(self) -> Gtk.Widget:
        self.entry = Gtk.Entry()
        self.entry.set_placeholder_text(L("粘贴视频链接，或拖入一个文件"))
        self.entry.get_accessible().set_name(L("粘贴视频链接，或拖入一个文件"))
        self.entry.connect("changed", lambda *_: self._fail(None))
        self.entry.connect("activate", lambda *_: self._begin())
        pick = ui.hbox(8)
        pick.pack_start(self.entry, True, True, 0)
        pick.pack_start(ui.soft_button(L("选择文件…"), self._choose_file), False, False, 0)
        languages = choice([(t, dubbing.target_name(t)) for t in dubbing.TARGETS], self.target, lambda v: self._set("target", v))
        qualities = ui.segmented([(q, dubbing.quality_name(q)) for q in dubbing.QUALITIES], self.quality,
                                 lambda v: self._set("quality", v))
        self.hint = ui.text("", 11, "tertiary", width_chars=40)
        formats = ui.segmented([(f, f.upper()) for f in dubbing.FORMATS], self.format, lambda v: self._set("format", v))
        self.format_hint = ui.text("", 11, "tertiary", width_chars=40)
        self.place = ui.text("", 11, "tertiary", wrap=False)
        self.place.set_ellipsize(Pango.EllipsizeMode.MIDDLE)
        rows = ui.boxed([ui.prow(L("配成"), languages), ui.prow(L("质量"), qualities, subtitle_widget=self.hint),
                         ui.prow(L("格式"), formats, subtitle_widget=self.format_hint),
                         ui.prow(L("存到"), ui.soft_button(L("更改…"), self._choose_folder), subtitle_widget=self.place)])
        self.needs = ui.text("", 12, "secondary", width_chars=60)
        self.problem = ui.text("", 12, "warn", width_chars=60)
        for quiet in (self.needs, self.problem):
            quiet.set_no_show_all(True)
        self.go = ui.button(L("开始配音"), self._begin, "darkbtn")
        self.go.set_size_request(-1, 38)
        return ui.vbox(12, pick, rows, self.needs, self.problem, self.go,
                       ui.text(L("只给你有权使用的视频配音，也不要冒用别人的嗓音。结果会标明由 AI 配音。"), 11, "tertiary", width_chars=60))

    def _set(self, name: str, value: str) -> None:
        setattr(self, name, value)
        s = self.app.settings
        s.dubTarget, s.dubQuality, s.dubFormat = self.target, self.quality, self.format
        s.save()
        self.refresh()

    def _fail(self, message: str | None) -> None:
        ui.retext(self.problem, message or "")
        self.problem.set_visible(bool(message))

    def _key(self, _w, event) -> bool:
        if event.keyval == Gdk.KEY_Escape:
            self.hide()
            return True
        return False

    def _dropped(self, _w, _ctx, _x, _y, data, _info, _time) -> None:
        uris = data.get_uris()
        text = Gio.File.new_for_uri(uris[0]).get_path() or uris[0] if uris else data.get_text()
        if text:
            self.entry.set_text(text.strip())

    def _choose_file(self) -> None:
        d = Gtk.FileChooserDialog(title=L("选择文件…"), transient_for=self, action=Gtk.FileChooserAction.OPEN)
        d.add_buttons(L("取消"), Gtk.ResponseType.CANCEL, L("打开"), Gtk.ResponseType.ACCEPT)
        media = Gtk.FileFilter()
        media.set_name(L("视频和音频"))
        for ext in dubbing.MEDIA_EXTENSIONS:
            media.add_pattern("*." + ext)
            media.add_pattern("*." + ext.upper())
        every = Gtk.FileFilter()
        every.set_name(L("所有文件"))
        every.add_pattern("*")
        d.add_filter(media)
        d.add_filter(every)
        if d.run() == Gtk.ResponseType.ACCEPT:
            self.entry.set_text(d.get_filename() or "")
        d.destroy()

    def _choose_folder(self) -> None:
        d = Gtk.FileChooserDialog(title=L("配好音的视频存到哪里"), transient_for=self, action=Gtk.FileChooserAction.SELECT_FOLDER)
        d.add_buttons(L("取消"), Gtk.ResponseType.CANCEL, L("存到这里"), Gtk.ResponseType.ACCEPT)
        d.set_create_folders(True)
        d.set_current_folder(self.folder if os.path.isdir(self.folder) else os.path.expanduser("~"))
        if d.run() == Gtk.ResponseType.ACCEPT and d.get_filename():
            self.folder = self.app.settings.dubFolder = d.get_filename()
            self.app.settings.save()
        d.destroy()
        self.refresh()

    def _begin(self) -> None:
        if not self.go.get_sensitive():
            return
        src = dubbing.source(self.entry.get_text())
        if src is None:
            self._fail(L("这不是视频链接，也不是这台电脑上的文件。"))
            return
        self.go.set_sensitive(False)
        target, quality, fmt, folder = self.target, self.quality, self.format, self.folder

        def run():
            error = self.app.dubs.start(src, target, quality, fmt, folder)
            if error is None and self.app.listen.listening:
                self.app.dubs.hold()
            GLib.idle_add(lambda: done(error) and False)

        def done(error):
            self.go.set_sensitive(True)
            if error is None:
                self.entry.set_text("")
            self._fail({None: None, "bad_source": L("这不是视频链接，也不是这台电脑上的文件。"),
                        "bad_output_dir": dubbing.problem("output_failed")}.get(error, L("本地 AI 没有回应，过一会儿再试。")))
        threading.Thread(target=run, daemon=True).start()

    def refresh(self) -> None:
        ui.retext(self.hint, dubbing.quality_hint(self.quality))
        ui.retext(self.format_hint, dubbing.format_hint(self.format))
        ui.retext(self.place, short_path(self.folder))
        self.place.set_tooltip_text(self.folder)
        count = dubbing.missing(self.app.dubs.listing, self.target, self.quality)
        ui.retext(self.needs, LF("第一次会下载 %@ 的配音组件。", dubbing.size(count)) if count else "")
        self.needs.set_visible(count > 0)
        self._render()

    def _render(self) -> None:
        jobs = self.app.dubs.jobs
        shape = [(j["id"], j.get("state"), j.get("title"), j.get("error"), j["id"] in self.app.dubs.held) for j in jobs]
        if shape != self._shown:
            self._shown = shape
            self._progress = {}
            ui.clear(self.jobs)
            for job in jobs:
                self.jobs.pack_start(self._card(job), False, False, 0)
            self.jobs.show_all()
        for job in jobs:
            line, bar = self._progress[job["id"]]
            ui.retext(line, self._describe(job))
            if bar is not None:
                bar.set_fraction(max(0.0, min(1.0, float(job.get("percent") or 0) / 100)))

    def _describe(self, job: dict) -> str:
        state, percent = job.get("state"), "%d%%" % round(float(job.get("percent") or 0))
        if state == "done":
            return "%s · %s" % (dubbing.target_name(job.get("target") or ""), L("配音完成"))
        if state == "failed":
            return dubbing.problem(job.get("error"))
        if state == "paused":
            return L("会议期间暂停，结束后自动继续") if job["id"] in self.app.dubs.held else "%s · %s" % (L("已暂停"), percent)
        if state == "queued":
            return L("排队中")
        return "%s · %s" % (dubbing.stage_name(job.get("stage") or ""), percent)

    def _card(self, job: dict) -> Gtk.Widget:
        state, job_id = job.get("state"), job["id"]
        title = ui.text(job.get("title") or "", 14, "ink", bold=True, wrap=False)
        title.set_tooltip_text(job.get("title") or "")
        line = ui.text(self._describe(job), 12, "warn" if state == "failed" else "secondary", width_chars=30)
        words = ui.vbox(3, title, line)
        words.set_valign(Gtk.Align.CENTER)
        row = ui.hbox(8)
        row.pack_start(words, True, True, 0)

        def act(name):
            return lambda: threading.Thread(target=getattr(self.app.dubs, name), args=(job_id,), daemon=True).start()
        actions = []
        output = job.get("output")
        if state == "done" and output:
            actions.append(ui.soft_button(L("播放"), lambda: self._play(output), dark=True))
            actions.append(ui.icon_button("folder-symbolic", L("在文件夹中显示"), lambda: self._reveal(output)))
        if dubbing.active(job):
            actions.append(ui.icon_button("media-playback-pause-symbolic", L("暂停"), act("pause")))
        if state in ("paused", "failed"):
            actions.append(ui.soft_button(L("继续") if state == "paused" else L("重试"), act("resume")))
        actions.append(ui.icon_button("user-trash-symbolic", L("移除"), lambda: self._remove(job)))
        for a in actions:
            a.set_valign(Gtk.Align.CENTER)
            row.pack_start(a, False, False, 0)
        body = ui.vbox(10, row)
        bar = None
        if state not in ("done", "failed"):
            bar = Gtk.ProgressBar()
            body.pack_start(bar, False, False, 0)
        self._progress[job_id] = (line, bar)
        return ui.panel(ui.pad(body, 14, 14, 14, 16), "boxed")

    def _tell(self, title: str, body: str, action: str | None = None) -> bool:
        d = Gtk.Dialog(transient_for=self, modal=True)
        d.set_decorated(False)
        d.set_resizable(False)
        ui.classes(d, "endask")
        row = ui.hbox(8)
        row.set_halign(Gtk.Align.END)
        row.pack_start(ui.button(L("取消") if action else L("好"), lambda: d.response(Gtk.ResponseType.CANCEL), "outline"), False, False, 0)
        if action:
            row.pack_start(ui.button(action, lambda: d.response(Gtk.ResponseType.ACCEPT), "darkbtn"), False, False, 0)
        texts = ui.vbox(6, ui.text(title, 15, "ink", bold=True, width_chars=36), ui.text(body, 12, "secondary", width_chars=36))
        d.get_content_area().pack_start(ui.pad(ui.vbox(18, texts, row), 22, 22), True, True, 0)
        d.get_content_area().show_all()
        yes = d.run() == Gtk.ResponseType.ACCEPT
        d.destroy()
        return yes

    def _remove(self, job: dict) -> None:
        if job.get("state") != "done" and not self._tell(L("移除这次配音？"), L("已经做好的部分会删掉，原视频不受影响。"), L("移除")):
            return
        threading.Thread(target=self.app.dubs.remove, args=(job["id"],), daemon=True).start()

    def _play(self, path: str) -> None:
        if not os.path.isfile(path):
            self._tell(L("找不到视频"), LF("%@ 已被移动或删除。", path))
            return
        try:
            Gio.AppInfo.launch_default_for_uri(Gio.File.new_for_path(path).get_uri(), None)
        except GLib.Error as e:
            Log.d("dub: not opened (%s)" % type(e).__name__)
            self._reveal(path)

    def _reveal(self, path: str) -> None:
        from .records_window import show_in_folder
        show_in_folder(path)
