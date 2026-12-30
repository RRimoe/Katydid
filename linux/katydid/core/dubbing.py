from __future__ import annotations

import os
from urllib.parse import urlsplit

from .strings import L

TARGETS = ("it", "en", "es", "fr", "de", "pt")
QUALITIES = ("fast", "balanced", "cinema")
FORMATS = ("mp4", "mkv")
MEDIA_EXTENSIONS = ("mp4", "mkv", "mov", "webm", "avi", "m4v", "ts", "mp3", "m4a", "wav", "flac", "ogg")


def active(job: dict) -> bool:
    return job.get("state") in ("queued", "running")


def missing(listing: dict | None, target: str, quality: str) -> int:
    try:
        return int(listing["missing_bytes"][target][quality])
    except (KeyError, TypeError, ValueError):
        return 0


def source(typed: str | None) -> str | None:
    text = (typed or "").strip().strip('"').strip()
    if not text:
        return None
    if text.startswith("file://"):
        from urllib.parse import unquote
        text = unquote(urlsplit(text).path)
    if os.path.isabs(text):
        return text if os.path.isfile(text) else None
    if "://" not in text and "." in text and "/" in text and " " not in text:
        text = "https://" + text
    try:
        u = urlsplit(text)
    except ValueError:
        return None
    ok = u.scheme in ("http", "https") and "." in (u.hostname or "") and not any(c.isspace() for c in text)
    return text if ok else None


def target_for(target: str) -> str:
    code = target.split("-")[0]
    return code if code in TARGETS else "en"


def target_name(code: str) -> str:
    return {"it": L("意大利语"), "es": L("西班牙语"), "fr": L("法语"), "de": L("德语"), "pt": L("葡萄牙语")}.get(code) or L("英语")


def quality_name(quality: str) -> str:
    return {"fast": L("快速"), "cinema": L("影院")}.get(quality) or L("均衡")


def quality_hint(quality: str) -> str:
    return {
        "fast": L("每句只译一版，最快完成。"),
        "cinema": L("人声和配乐分得最干净，每句最多配六遍音，留下最像原声的；最慢。"),
    }.get(quality) or L("每句试几版译文、最多配三遍音，留下最像原声又合拍的。")


def format_hint(fmt: str) -> str:
    if fmt == "mkv":
        return L("画面和原声原样保留；iPhone 和 iPad 上要用 VLC 之类的播放器。")
    return L("iPhone、电视和大多数设备都能直接播放。少见的画面格式会先转换，保存会慢一些。")


def stage_name(stage: str) -> str:
    return {
        "setup": L("下载配音所需的组件"),
        "download": L("下载视频"),
        "extract": L("提取声音"),
        "separate": L("分开人声和配乐"),
        "listen": L("听写并区分说话人"),
        "translate": L("翻译台词"),
        "voice": L("用原来的嗓音配音"),
        "check": L("检查配音"),
        "mix": L("混音"),
        "export": L("保存视频"),
    }.get(stage) or L("排队中")


def problem(code: str | None) -> str:
    return {
        "download_failed": L("组件没下载完，检查网络后再试。"),
        "models_missing": L("本地模型没能加载，请在设置里检查 Katydid 本地 AI。"),
        "unsupported_system": L("这台电脑还不支持配音。"),
        "no_audio": L("这个视频没有声音。"),
        "bad_media": L("读不了这个文件。"),
        "link_login": L("这个视频要登录才能看，Katydid 下载不了。"),
        "link_drm": L("这个视频有版权保护，下载不了。"),
        "link_unsupported": L("这个链接里没找到视频。"),
        "link_unavailable": L("这个视频已删除、不公开，或在你的地区看不了。"),
        "link_failed": L("视频没下载下来，过一会儿再试。"),
        "no_speech": L("没听到有人说话。"),
        "same_language": L("视频说的已经是这种语言。"),
        "separation_failed": L("人声没能分离出来。"),
        "translation_failed": L("台词没能翻译。"),
        "voice_failed": L("配音没能生成。"),
        "mix_failed": L("配音没能混进视频。"),
        "output_failed": L("没能保存到这个文件夹，检查权限和剩余空间。"),
    }.get(code or "") or L("配音出错了，可以再试一次。")


def size(count: int) -> str:
    return "%.1f GB" % (count / 1e9) if count >= 1_000_000_000 else "%d MB" % max(1, count // 1_000_000)


class DubQueue:
    def __init__(self, sidecar, run, on_change=lambda: None, on_end=lambda job: None):
        self.sidecar = sidecar
        self.run = run
        self.on_change = on_change
        self.on_end = on_end
        self.listing: dict | None = None
        self.followed: set = set()
        self.held: set = set()

    @property
    def jobs(self) -> list:
        return (self.listing or {}).get("jobs") or []

    @property
    def busy(self) -> bool:
        return any(active(j) for j in self.jobs)

    def refresh(self) -> None:
        listing = self.sidecar.dubs()
        if listing is None:
            return
        before, self.listing = self.listing, listing
        for job in self.jobs:
            if active(job):
                self.followed.add(job["id"])
            elif job["id"] in self.followed:
                self.followed.discard(job["id"])
                if job.get("state") in ("done", "failed"):
                    self.on_end(job)
        if listing != before:
            self.on_change()

    def poll(self) -> None:
        if self.busy:
            self.run(self.refresh)

    def start(self, src: str, target: str, quality: str, fmt: str, folder: str) -> str | None:
        if not self.sidecar.ensure_running():
            return "internal"
        error = self.sidecar.start_dub(src, target, quality, fmt, folder)
        self.refresh()
        return error

    def pause(self, job_id: str) -> None:
        self.sidecar.dub_action("pause", job_id)
        self.refresh()

    def resume(self, job_id: str) -> None:
        self.held.discard(job_id)
        self.sidecar.dub_action("resume", job_id)
        self.refresh()

    def remove(self, job_id: str) -> None:
        self.followed.discard(job_id)
        self.held.discard(job_id)
        self.sidecar.dub_action("remove", job_id)
        self.refresh()

    def hold(self) -> None:
        for job in self.jobs:
            if active(job):
                self.held.add(job["id"])
                self.sidecar.dub_action("pause", job["id"])
        if self.held:
            self.refresh()

    def release(self) -> None:
        if not self.held:
            return
        for job_id in sorted(self.held):
            self.sidecar.dub_action("resume", job_id)
        self.held.clear()
        self.refresh()
