from __future__ import annotations

import math

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
from gi.repository import Gdk, Gio, GLib, Gtk, Pango  # noqa: E402

from ..core.strings import L  # noqa: E402

CSS = b"""
* { font-family: "Noto Sans", sans-serif; font-size: 13px; }
window, dialog { background-color: #0F1218; color: #F1F5F9; }
.ground { background-color: #0F1218; }
.sheet, .sheet viewport { background-color: #151922; }
.soft-bar { background-color: #0F1218; }
.pinned-bar { background-color: #151922; border-bottom: 1px solid #2A3140; }
button.pinned-title { background: none; border: none; box-shadow: none; padding: 0; min-height: 0; }

headerbar.katydid { background-image: none; background-color: #151922; border: none; box-shadow: none; min-height: 44px; padding: 0 6px; }
headerbar.katydid.ground-bar { background-color: #0F1218; }
headerbar.katydid .title { font-weight: 700; font-size: 13px; color: #F1F5F9; }
headerbar.katydid button.titlebutton { background-image: none; background-color: transparent; border: none; box-shadow: none; min-width: 26px; min-height: 26px; padding: 0; margin: 0 1px; border-radius: 6px; color: #94A3B8; -gtk-icon-shadow: none; }
headerbar.katydid button.titlebutton:hover { background-color: rgba(255,255,255,0.08); color: #F1F5F9; }
headerbar.katydid button.titlebutton image { -gtk-icon-transform: scale(0.8); }
headerbar.katydid separator { background: none; min-width: 4px; }
headerbar.records-bar { padding-left: 0; }
.sidebar-top { background-color: #0F1218; border-right: 1px solid #2A3140; margin: 0; }

.ink { color: #F1F5F9; }
.body { color: #CBD5E1; }
.secondary { color: #94A3B8; }
.tertiary { color: #64748B; }
.accent { color: #E8552B; }
.link { color: #38BDF8; }
.warn { color: #FBBF24; }
.ok { color: #34D399; }
.heading { font-weight: 700; color: #F1F5F9; }
.mono { font-family: "Ubuntu Sans Mono", monospace; }

button { min-height: 22px; font-size: 12px; -gtk-icon-shadow: none; text-shadow: none; }
button.pill { border-radius: 14px; padding: 3px 12px; }
button.accentbtn { background-image: none; background-color: #E8552B; color: #FFFFFF; border: none; box-shadow: none; font-weight: 500; }
button.accentbtn:hover { background-color: #D44A22; }
button.accentbtn image { color: #FFFFFF; }
button.darkbtn { background-image: none; background-color: #00C885; color: #091311; border: none; box-shadow: none; border-radius: 7px; padding: 4px 14px; font-weight: 700; }
button.darkbtn label, button.darkbtn image { color: #091311; }
button.darkbtn:hover { background-color: #1ED897; }
button.darkbtn:disabled { background-color: #2A3140; }
button.darkbtn:disabled label { color: #64748B; }
button.darkbtn.pill { border-radius: 14px; }
button.livepill { background-image: none; background-color: rgba(232,85,43,0.18); color: #FF906D; border: none; box-shadow: none; }
button.outline { background-image: none; background-color: #1C212C; border: 1px solid #2A3140; box-shadow: none; border-radius: 7px; padding: 3px 10px; color: #F1F5F9; }
button.outline:hover { background-color: #242B3A; }
button.quietbtn { background-image: none; background-color: transparent; border: none; box-shadow: none; border-radius: 7px; padding: 3px 8px; color: #F1F5F9; }
button.quietbtn:hover { background-color: rgba(255,255,255,0.08); }
button.dangertext { background-image: none; background-color: transparent; border: none; box-shadow: none; color: #F87171; padding: 3px 10px; }
button.dangertext:hover { background-color: rgba(248,113,113,0.12); }
button.iconbtn { background-image: none; background-color: transparent; border: none; box-shadow: none; border-radius: 7px; min-width: 28px; min-height: 28px; padding: 0; color: #94A3B8; }
button.iconbtn:hover { background-color: rgba(255,255,255,0.08); color: #F1F5F9; }
button.iconbtn.stop { background-color: rgba(232,85,43,0.18); color: #E8552B; }
button.iconbtn.stop image { color: #E8552B; }
button.linkrow { background-image: none; background-color: transparent; border: none; box-shadow: none; border-radius: 0; padding: 0; }
button.linkrow:hover { background-color: #242B3A; }

switch { background-image: none; background-color: #2A3140; border: none; box-shadow: none; border-radius: 10px; min-width: 15px; min-height: 18px; font-size: 0; color: transparent; }
switch:checked { background-color: #00C885; }
switch slider { background-image: none; background-color: #F1F5F9; border: none; border-radius: 8px; min-width: 14px; min-height: 14px; margin: 2px; box-shadow: 0 1px 2px rgba(0,0,0,0.45); }
switch image { color: transparent; -gtk-icon-transform: scale(0); }
combobox button, combobox button.combo { background-image: none; background-color: #1C212C; border: 1px solid #2A3140; box-shadow: none; border-radius: 6px; min-height: 22px; padding: 1px 6px 1px 8px; color: #F1F5F9; }
combobox button:hover { background-color: #242B3A; }
combobox arrow { -gtk-icon-source: -gtk-icontheme("pan-down-symbolic"); min-width: 12px; min-height: 12px; color: #94A3B8; }
combobox cellview, combobox button label { font-size: 12px; color: #F1F5F9; }
entry { background-image: none; background-color: #151922; border: 1px solid #2A3140; box-shadow: none; border-radius: 7px; min-height: 26px; padding: 0 9px; font-size: 13px; color: #F1F5F9; caret-color: #00C885; }
entry:focus { border-color: #00C885; box-shadow: 0 0 0 2px rgba(0,200,133,0.22); }
entry.error { border-color: #F87171; }
entry.search { background-color: #1C212C; border-color: transparent; min-height: 28px; font-size: 12px; }
entry.search:focus { background-color: #242B3A; }
entry selection, label selection { background-color: rgba(0,200,133,0.28); color: #F1F5F9; }
popover, popover.background { background-color: #1C212C; border: 1px solid #2A3140; border-radius: 10px; box-shadow: 0 8px 24px rgba(0,0,0,0.45); padding: 0; }
menu, .menu, .context-menu { background-color: #1C212C; border: 1px solid #2A3140; border-radius: 8px; padding: 4px; }
menu menuitem, .menu menuitem { font-size: 13px; padding: 4px 10px; border-radius: 5px; min-height: 22px; color: #F1F5F9; }
menu menuitem:hover, .menu menuitem:hover { background-color: #242B3A; color: #F1F5F9; }
menu menuitem:disabled label { color: #64748B; font-size: 11px; }
scrollbar { background-color: transparent; border: none; }
scrollbar slider { background-color: rgba(148,163,184,0.28); border: none; border-radius: 4px; min-width: 6px; min-height: 6px; }
scrollbar slider:hover { background-color: rgba(148,163,184,0.48); }
tooltip, tooltip.background { background-color: #242B3A; border-radius: 6px; border: 1px solid #2A3140; box-shadow: none; }
tooltip label { color: #F1F5F9; font-size: 12px; }
spinner { color: #00C885; }

.segmented { background-color: #151922; border-radius: 8px; padding: 2px; border: 1px solid #2A3140; }
.segmented button { background-image: none; background-color: transparent; border: none; box-shadow: none; border-radius: 6px; min-height: 22px; padding: 0 10px; color: #94A3B8; font-size: 12px; }
.segmented.big { border-radius: 10px; padding: 3px; }
.segmented.big button { min-height: 28px; border-radius: 8px; font-size: 13px; }
.segmented button:checked label { font-weight: 700; color: #F1F5F9; }
.panel.dark .segmented { background-color: #151922; }
.panel.dark .segmented button:checked { background-color: #242B3A; }
.panel.dark .segmented button:checked label { color: #F1F5F9; }
.segmented button:checked { background-color: #242B3A; color: #F1F5F9; box-shadow: 0 1px 2px rgba(0,0,0,0.35); font-weight: 500; }

.endingstrip { background-color: rgba(232,85,43,0.16); border-radius: 12px; }
.notice { background-color: #1C212C; border-radius: 12px; }
dialog.endask { background-color: #1C212C; border: 1px solid #2A3140; border-radius: 12px; }
.sharehit { background-color: rgba(232,85,43,0.16); border-radius: 8px; }
.sharefield { background-color: #151922; border-radius: 6px; }
.copybtn button.outline:first-child { border-top-right-radius: 0; border-bottom-right-radius: 0; }
.copybtn button.outline.arrow { border-top-left-radius: 0; border-bottom-left-radius: 0; border-left-width: 0; padding: 3px 5px; }
.copybtn button.outline.arrow image { color: #94A3B8; }
dialog.sharesheet separator { background-color: #2A3140; min-height: 1px; }
dialog.sharesheet entry.mono { font-family: "Ubuntu Sans Mono", monospace; }
.notice.error { background-color: rgba(248,113,113,0.16); }
.statusline { background-color: #1C212C; border-radius: 10px; min-height: 36px; }
.statusdot { border-radius: 3px; min-width: 6px; min-height: 6px; background-color: #64748B; }
.statusdot.waiting { background-color: #FBBF24; }
.statusdot.needsyou { background-color: #F87171; }
button.quietbtn.statusaction, button.quietbtn.statusaction:hover { background-color: transparent; padding: 4px 0; min-width: 0; }
.panel.dark .endingstrip { background-color: rgba(232,85,43,0.16); }
.panel.dark .statusline, .panel.dark .notice { background-color: #1C212C; }
.panel.dark .notice.error { background-color: rgba(248,113,113,0.18); }
.panel.dark .segmented button { color: #94A3B8; }
entry.notes-search { min-height: 32px; font-size: 13px; border-radius: 9px; }
.panel.dark entry.notes-search { background-color: #1C212C; color: #F1F5F9; }
button.iconbtn.on { background-color: #242B3A; color: #F1F5F9; }
.panel.dark button.iconbtn.on { background-color: #242B3A; }
.wide > scrolledwindow:first-child { border-right: 1px solid #2A3140; }
.boxed { background-color: #1C212C; border: 1px solid #2A3140; border-radius: 12px; }
.prow-top { border-top: 1px solid #2A3140; }
.warnrow { background-color: rgba(251,191,36,0.12); border-radius: 0 0 12px 12px; }
.warnrow label { color: #FDE68A; }
.group-title { font-weight: 700; color: #94A3B8; }
.profilecard { background-color: #1C212C; border: 1px solid #2A3140; border-radius: 12px; }
.profilecard.selected { border: 1.5px solid #00C885; background-color: #162522; }
progressbar trough { min-height: 6px; background-color: #2A3140; border-radius: 3px; border: none; }
progressbar progress { min-height: 6px; background-color: #00C885; border-radius: 3px; border: none; }

.aitag { border-radius: 6px; }
.aitag.ok { background-color: rgba(0,200,133,0.16); }
.aitag.ok label { color: #34D399; }
.aitag.off { background-color: #242B3A; }
.aitag.off label { color: #94A3B8; }
.aitag.ling { background-color: rgba(232,85,43,0.18); }
.aitag.ling label { color: #FF906D; }
.aitag.warn { background-color: rgba(251,191,36,0.16); }
.aitag.warn label { color: #FBBF24; }
.stepdisc { border-radius: 10px; min-width: 20px; min-height: 20px; }
.stepdisc.ok { background-color: rgba(0,200,133,0.16); }
.stepdisc.ok image { color: #34D399; }
.stepdisc.fail { background-color: rgba(248,113,113,0.18); }
.stepdisc.fail image { color: #F87171; }
.stepdisc.busy { background-color: rgba(251,191,36,0.16); }
.stepdisc.busy image { color: #FBBF24; }
.stepdisc.running { background-color: rgba(232,85,43,0.18); }
.stepdisc.running image { color: #FF906D; }
.stepdisc.off { background-color: #242B3A; }
.stepdisc.off image { color: #94A3B8; }
.stepwhy { color: #F87171; }
.stepwhy.busy { color: #FBBF24; }
.proxybox { background-color: #242B3A; border-radius: 8px; }
.proxybox label { color: #CBD5E1; }
.warnstrip { background-color: rgba(251,191,36,0.14); border-radius: 10px; }
.warnstrip label { color: #FDE68A; }
.busyline { color: #FBBF24; }
.chip { background-color: #242B3A; border-radius: 5px; padding: 1px 6px; color: #F1F5F9; }
.chip.now { background-color: #E8552B; color: #FFFFFF; }
.chip.time { background-color: transparent; padding: 0; color: #38BDF8; }
.placetag { border-radius: 4px; border: 1px solid #2A3140; }
.placetag.room { background-color: #242B3A; border-color: #242B3A; }
.placetag label { color: #94A3B8; }
.foldertag { border-radius: 4px; background-color: #242B3A; }
.foldertag label { color: #94A3B8; }
.folderproblem { background-color: #151922; border-radius: 9px; }
.folderproblem.denied { background-color: rgba(232,85,43,0.16); }
button.folderoption { background-image: none; background-color: #1C212C; border: 1px solid #2A3140; box-shadow: none; border-radius: 9px; padding: 0; }
button.folderoption:hover { background-color: #242B3A; }
button.folderoption.picked, button.folderoption.picked:hover { background-color: #162522; border: 1.5px solid #00C885; }
button.folderoption image { color: #94A3B8; }
button.folderoption.picked image { color: #00C885; }
.metag { border-radius: 4px; border: 1px solid rgba(232,85,43,0.55); }
.metag label { color: #FF906D; }
.badge { background-color: rgba(0,200,133,0.16); border-radius: 5px; padding: 0 6px; color: #34D399; }
.softcard { background-color: #1C212C; border-radius: 12px; }
.summarycard { background-color: #1C212C; border-radius: 12px; }
.icon-tile { background-color: rgba(232,85,43,0.18); border-radius: 16px; }
.icon-tile image { color: #E8552B; }
.icon-tile.grey { background-color: #242B3A; }
.icon-tile.grey image { color: #94A3B8; }
.icon-tile.warn { background-color: rgba(251,191,36,0.16); }
.icon-tile.warn image { color: #FBBF24; }
.wavebar { background-color: #2A3140; border-radius: 3px; }
.wavebar.on { background-color: #00C885; }
.dotstep { background-color: #2A3140; border-radius: 3px; min-width: 6px; min-height: 6px; }
.dotstep.on { background-color: #00C885; min-width: 18px; }
.livedot { background-color: #E8552B; border-radius: 4px; min-width: 7px; min-height: 7px; box-shadow: 0 0 0 3px rgba(232,85,43,0.24); }
@keyframes breathe-dot { from { box-shadow: 0 0 0 0 rgba(232,85,43,0.6); } to { box-shadow: 0 0 0 6px rgba(232,85,43,0); } }
@keyframes breathe-mark { from { box-shadow: 0 0 0 0 rgba(232,85,43,0.55); } to { box-shadow: 0 0 0 8px rgba(232,85,43,0); } }
@keyframes breathe-dot6 { from { box-shadow: 0 0 0 0 rgba(232,85,43,0.6); } to { box-shadow: 0 0 0 5px rgba(232,85,43,0); } }
.livedot.small { min-width: 6px; min-height: 6px; border-radius: 3px; box-shadow: none; }
.livedot.small.breathing { animation: breathe-dot6 2s ease-out infinite; }
.livedot.breathing { animation: breathe-dot 2s ease-out infinite; }
.breathemark { border-radius: 6px; animation: breathe-mark 2.2s ease-out infinite; }
.breathemark.late { animation-delay: 1.1s; }
.idledot { background-color: #475569; border-radius: 4px; min-width: 7px; min-height: 7px; }
separator.hairline { background-color: #2A3140; min-height: 1px; margin: 4px 0; }
.statedot { background-color: #475569; border-radius: 4px; min-width: 8px; min-height: 8px; }
.statedot.ok { background-color: #34D399; }
.statedot.warn { background-color: #FBBF24; }
.statedot.error { background-color: #F87171; }
.statedot.live { background-color: #E8552B; }

.sidebar { background-color: #0F1218; border-right: 1px solid #2A3140; }
.sidebar list, .sidebar viewport { background-color: #0F1218; }
.sidebar list row { border-radius: 8px; margin: 0 10px; padding: 0; }
.sidebar list row:selected, .sidebar list row:selected:hover { background-color: #1C212C; }
.sidebar list row:selected label { color: #F1F5F9; }
.sidebar list row:hover { background-color: #151922; }
.group-label { font-weight: 700; color: #64748B; }
.transcript-row { border-top: 1px solid #2A3140; }
.transcript-row.hover { background-color: #1C212C; border-radius: 10px; border-top-color: transparent; }
.transcript-row.playing { background-color: rgba(0,200,133,0.14); border-radius: 10px; border-top-color: transparent; }
button.timelink { background-image: none; background-color: transparent; border: none; box-shadow: none; padding: 0; min-height: 0; min-width: 0; }
button.timelink:hover label { text-decoration-line: underline; }
.transcript-row button.timelink:hover label { text-decoration-line: none; }

.playerbar { background-color: #1C212C; border-radius: 12px; }
.playerstrip { background-color: #151922; border-top: 1px solid #2A3140; }
button.backpill { background-image: none; background-color: #00C885; border: none; border-radius: 17px; min-height: 34px; padding: 0 16px; box-shadow: 0 4px 12px rgba(0,0,0,0.45); }
button.backpill:hover { background-color: #1ED897; }
button.backpill label { color: #091311; font-weight: 700; }
.pillwave .stick { background-color: #091311; border-radius: 1px; }
.playbars .stick { background-color: #00C885; border-radius: 2px; }
button.playround { background-image: none; background-color: #00C885; border: none; box-shadow: none; border-radius: 16px; min-width: 32px; min-height: 32px; padding: 0; }
button.playround:hover { background-color: #1ED897; }
button.playround image { color: #091311; }
button.ratebtn { background-image: none; background-color: #242B3A; border: none; box-shadow: none; border-radius: 6px; min-height: 0; min-width: 0; padding: 2px 7px; color: #F1F5F9; }
button.ratebtn:hover { background-color: #2E374A; }
scale.playerscale { padding: 0; margin: 0; }
scale.playerscale trough { background-image: none; background-color: #2A3140; border: none; box-shadow: none; border-radius: 2px; min-height: 4px; }
scale.playerscale highlight { background-image: none; background-color: #00C885; border: none; border-radius: 2px; min-height: 4px; }
scale.playerscale slider { background-image: none; background-color: #F1F5F9; border: 1px solid #00C885; box-shadow: 0 1px 2px rgba(0,0,0,0.45); border-radius: 7px; min-width: 12px; min-height: 12px; margin: -5px 0; }
scale.playerscale slider:hover { background-color: #FFFFFF; border-color: #1ED897; }
.spk1 { color: #34D399; } .spk2 { color: #A78BFA; } .spk3 { color: #F472B6; } .spk4 { color: #FBBF24; }
button.spkchip { background-image: none; background-color: #242B3A; border: none; box-shadow: none; border-radius: 11px; padding: 0 9px; min-height: 22px; }
button.spkchip:hover { background-color: #2E374A; }
button.spklabel { background-image: none; background-color: transparent; border: none; box-shadow: none; padding: 0 4px 0 0; min-height: 0; }
button.spklabel:hover { background-color: #242B3A; }
button.pick { background-image: none; background-color: #1C212C; border: 1px solid #2A3140; box-shadow: none; border-radius: 7px; padding: 1px 9px; min-height: 24px; color: #F1F5F9; }
button.pick.chosen { background-color: #00C885; color: #091311; border-color: #00C885; }
button.underline label { text-decoration-line: underline; }

button.listenpill { background-image: none; background-color: #1C212C; border: 1px solid #2A3140; box-shadow: none; border-radius: 16px; min-height: 30px; padding: 0 12px 0 6px; }
button.listenpill:hover { background-color: #242B3A; }
.listenpill.live { background-color: #1C212C; border: 1px solid rgba(232,85,43,0.45); border-radius: 16px; padding: 4px 4px 4px 5px; min-height: 24px; }
.listenpill.live.ending { padding-left: 4px; }
label.tnum { font-feature-settings: "tnum"; }
label.err { color: #F87171; }
headerbar .listenpill.live button.pillshow, headerbar .listenpill.live button.pillend, headerbar .listenpill.live button.pillkeep {
  min-height: 24px; margin: 0; padding-top: 0; padding-bottom: 0; border: none; }
headerbar .listenpill.live button.pillshow { padding: 0; }
.listenpill.live label { color: #F1F5F9; }
button.pillshow { background-image: none; background-color: transparent; border: none; box-shadow: none; padding: 0; min-height: 24px; }
button.pillend { background-image: none; background-color: #E8552B; color: #FFFFFF; border: none; box-shadow: none; border-radius: 12px; min-height: 24px; padding: 0 12px; font-weight: 700; }
button.pillend:hover { background-color: #D44A22; }
button.pillend label { color: #FFFFFF; }
button.pillkeep { background-image: none; background-color: #00C885; color: #091311; border: none; box-shadow: none; border-radius: 12px; min-height: 24px; padding: 0 12px; font-weight: 700; }
button.pillkeep:hover { background-color: #1ED897; }
button.pillkeep label { color: #091311; }
.listenpill.live button.pillkeep label { color: #091311; }
.listenpill.live label.countdown { color: #FF906D; }
.listenpill.live label.dim { color: #94A3B8; }
.pillsep { background-color: #2A3140; min-width: 1px; min-height: 14px; }
.meterbar { background-color: #00C885; border-radius: 2px; }
.toast { background-color: #1C212C; border: 1px solid #2A3140; border-radius: 10px; padding: 2px 4px 2px 14px; box-shadow: 0 6px 18px rgba(0,0,0,0.45); }
.toast label { color: #F1F5F9; }
.toast button { background-image: none; background-color: rgba(255,255,255,0.12); color: #F1F5F9; border: none; box-shadow: none; border-radius: 6px; padding: 1px 10px; }
.toast button label { color: #F1F5F9; }
.toast button.undo { background-color: transparent; padding: 1px 6px; }
.toast button.undo label { color: #34D399; font-weight: 700; }

.fixchip { background-color: #242B3A; border-radius: 6px; }
.panel.dark .fixchip { background-color: #242B3A; }
button.fixlink { background: none; border: none; box-shadow: none; padding: 0; min-height: 0; color: #38BDF8; font-size: 11px; font-weight: 500; }
button.fixlink label { color: #38BDF8; }
.fixcard { background-color: #1C212C; border: 1px solid #2A3140; border-radius: 10px; box-shadow: 0 4px 10px rgba(0,0,0,0.35); }
.panel.dark .fixcard { background-color: #1C212C; border-color: #2A3140; }
.fixbanner { background-color: rgba(232,85,43,0.14); border: 1px solid rgba(232,85,43,0.32); border-radius: 12px; }
button.softbtn { background-image: none; background-color: #242B3A; border: none; box-shadow: none; border-radius: 7px; padding: 4px 14px; color: #CBD5E1; }
button.softbtn:hover { background-color: #2E374A; }
button.softbtn:disabled { background-color: #1C212C; color: #64748B; }
button.softbtn:disabled label { color: #64748B; }
.fixeditor { border: 1px solid #00C885; border-radius: 8px; background-color: #151922; }
.fixeditor text { background-color: #151922; color: #F1F5F9; }
.heardchip { background-color: #242B3A; border-radius: 5px; }
.dashed { border: 1px dashed #2A3140; border-radius: 9px; }

.notes-window { background-color: transparent; }
.panel .speakbox { background-color: rgba(232,85,43,0.14); border-radius: 12px; }
.panel.dark .speakbox { background-color: rgba(232,85,43,0.14); }
.panel { background-color: #151922; border-radius: 14px; border: 1px solid #2A3140; }
.panel .livebox { background-color: #1C212C; border-radius: 14px; }
.panel .livebox .ink, .panel .livebox .heading { color: #F1F5F9; }
.panel .livebox .secondary, .panel .livebox .tertiary { color: #94A3B8; }
.panel .livebox .accent { color: #FF906D; }
.panel .livebox .spk1 { color: #34D399; } .panel .livebox .spk2 { color: #A78BFA; }
.panel .livebox .spk3 { color: #F472B6; } .panel .livebox .spk4 { color: #FBBF24; }
.panel .livebox .icon-tile.grey { background-color: #242B3A; }
.panel .livebox .icon-tile.grey image, .panel .livebox .icon-tile.warn image { color: #CBD5E1; }
.panel .livebox .icon-tile.warn { background-color: rgba(232,85,43,0.22); }
.panel .livebox button.outline { background-color: #242B3A; border-color: #2A3140; color: #F1F5F9; }
.panel .livebox.light { background-color: #1C212C; }
.panel .livebox.light .ink, .panel .livebox.light .heading { color: #F1F5F9; }
.panel .livebox.light .secondary, .panel .livebox.light .tertiary { color: #94A3B8; }
.panel .livebox.light .icon-tile.grey { background-color: #242B3A; }
.panel .livebox.light .icon-tile.grey image { color: #94A3B8; }
.panel .livebox.light .icon-tile.warn image { color: #FBBF24; }
.panel .livebox.light button.outline { background-color: #242B3A; border-color: #2A3140; color: #F1F5F9; }
.panel .footer { border-top: none; }
.panel.dark .livebox.light { background-color: #1C212C; }
.panel.dark .livebox.light .ink, .panel.dark .livebox.light .heading { color: #F1F5F9; }
.panel.dark .livebox.light .secondary, .panel.dark .livebox.light .tertiary { color: #94A3B8; }
.panel.dark .livebox.light .icon-tile.grey { background-color: #242B3A; }
.panel.dark .livebox.light .icon-tile.grey image { color: #94A3B8; }
.panel.dark .livebox.light button.outline { background-color: #242B3A; border-color: #2A3140; color: #F1F5F9; }
.panel.dark { background-color: #151922; border-color: #2A3140; }
.panel.dark .livebox { background-color: #1C212C; }
.panel.dark .ink, .panel.dark .heading, .panel.dark button.iconbtn, .panel.dark button.iconbtn image { color: #F1F5F9; }
.panel.dark .body { color: #CBD5E1; }
.panel.dark .secondary, .panel.dark .tertiary { color: #94A3B8; }
.panel.dark .chip { background-color: #242B3A; color: #F1F5F9; }
.panel.dark .chip.now { background-color: #E8552B; }
.panel.dark .chip.time { background-color: transparent; color: #38BDF8; }
.panel.dark .placetag { border-color: #2A3140; }
.panel.dark .placetag.room { background-color: #242B3A; border-color: #242B3A; }
.panel.dark .placetag label { color: #94A3B8; }
.panel.dark .metag label { color: #FF906D; }
.panel.dark .link { color: #38BDF8; }
.panel.dark .badge { background-color: rgba(0,200,133,0.16); color: #34D399; }
.panel.dark button.iconbtn:hover { background-color: rgba(255,255,255,0.08); }
.panel.dark button.iconbtn.stop { background-color: rgba(232,85,43,0.18); }
.panel.dark button.iconbtn.stop image { color: #E8552B; }
.panel.dark .icon-tile.grey { background-color: #242B3A; }
.panel.dark .icon-tile.grey image { color: #94A3B8; }
.panel.dark .icon-tile.warn { background-color: rgba(232,85,43,0.16); }
.panel.dark button.outline { background-color: #1C212C; border-color: #2A3140; color: #F1F5F9; }

.listenrow { background-color: rgba(232,85,43,0.14); border-radius: 12px; }
.panel.dark .listenrow { background-color: rgba(232,85,43,0.14); }
@keyframes soundbar { 0% { background-size: 100% 30%; } 50% { background-size: 100% 100%; } 100% { background-size: 100% 30%; } }
.soundbar { min-width: 3px; min-height: 22px; border-radius: 2px; background-image: linear-gradient(#00C885, #38BDF8);
            background-repeat: no-repeat; background-position: center; background-size: 100% 60%;
            animation: soundbar 1.1s ease-in-out infinite; }
.soundbar.b1 { animation-delay: -0.95s; } .soundbar.b2 { animation-delay: -0.8s; } .soundbar.b3 { animation-delay: -0.65s; }
@keyframes shimmer { from { background-position: 100% 0; } to { background-position: 0% 0; } }
.skeleton { border-radius: 5px; background-color: #1C212C; background-repeat: no-repeat; background-size: 300% 100%;
            background-image: linear-gradient(to right, #1C212C 0%, #1C212C 30%, #242B3A 50%, #1C212C 70%, #1C212C 100%);
            animation: shimmer 1.4s linear infinite; }
.skeleton.thin { border-radius: 4px; }
.panel.dark .skeleton { background-color: #1C212C;
            background-image: linear-gradient(to right, #1C212C 0%, #1C212C 30%, #242B3A 50%, #1C212C 70%, #1C212C 100%); }
.ghost { color: #475569; }
.panel.dark .ghost { color: #475569; }
.slot { border: 1.5px dashed #2A3140; border-radius: 12px; }
.panel.dark .slot { border-color: #2A3140; }
.pill { background-color: #242B3A; border-radius: 13px; }
.panel.dark .pill { background-color: #242B3A; }

levelbar trough { min-height: 6px; padding: 0; border: none; background-color: #2A3140; border-radius: 3px; }
levelbar block { min-height: 6px; border: none; border-radius: 3px; }
levelbar block.filled, levelbar block.low, levelbar block.high, levelbar block.full { background-color: #00C885; }
levelbar block.empty { background-color: transparent; }
entry.keyentry { border-radius: 10px; min-height: 34px; }

.stepbar { background-color: #2A3140; border-radius: 2px; min-height: 4px; }
.stepbar.on { background-color: #00C885; }
.bigcard { background-color: #1C212C; border: 1px solid #2A3140; border-radius: 18px; }
.raised { background-color: #151922; border-radius: 8px; }
.voicewash { background-color: #162522; }
.voicemeter { background-color: #162522; border-radius: 12px; }
.voicefail { background-color: rgba(248,113,113,0.16); border-radius: 12px; }
.voicefail label { color: #F87171; }
.voicerows { background-color: #1C212C; border: 1px solid #2A3140; border-radius: 14px; }
.voicepassage { background-color: #151922; border-radius: 14px; }
button.voiceplay { background-image: none; background-color: #242B3A; border: none; box-shadow: none; border-radius: 16px; min-width: 32px; min-height: 32px; padding: 0; color: #F1F5F9; }
button.voiceplay.accent { background-color: #00C885; color: #091311; }
button.voiceplay.accent image { color: #091311; }
button.voiceplay.accent spinner { color: #091311; }
checkbutton.voicecheck check { background-image: none; background-color: #151922; border: 1px solid #475569; border-radius: 4px; min-width: 14px; min-height: 14px; box-shadow: none; color: transparent; }
checkbutton.voicecheck check:checked { background-color: #00C885; border-color: #00C885; color: #091311; }
checkbutton.voicecheck check:disabled { background-color: #1C212C; }
checkbutton.voicecheck check:checked:disabled { background-color: #2A3140; border-color: #2A3140; }
.voicetag { background-color: #00C885; color: #091311; border-radius: 5px; padding: 1px 6px; }
.midcard { background-color: #1C212C; border: 1px solid #2A3140; border-radius: 12px; }
.tipcard { background-color: #1C212C; border-radius: 14px; }
.hair { background-color: #2A3140; min-height: 1px; }
.srccard { background-color: #1C212C; border: 1px solid #2A3140; border-radius: 14px; }
.srccard.on { border: 2px solid #00C885; }
.srcbadge { background-color: #242B3A; border-radius: 5px; padding: 0 6px; }
.srcbadge label { color: #94A3B8; }
.srcstep { background-color: #242B3A; border-radius: 6px; padding: 1px 7px 2px 7px; }
.srcstep label { color: #F1F5F9; }
.srcstep.on { background-color: #00C885; }
.srcstep.on label { color: #091311; }
.srccard flowbox, .srccard flowboxchild { padding: 0; background: none; }
button.quietbtn.greytext label { color: #94A3B8; }
button.ctapill { background-image: none; background-color: #00C885; border: none; box-shadow: none; border-radius: 22px; min-height: 44px; padding: 0 22px; }
button.ctapill:hover { background-color: #1ED897; }
button.ctapill label { color: #091311; font-weight: 700; }
.ctakeys { border: 1px solid rgba(9,19,17,0.35); border-radius: 5px; }
.ctakeys label { color: #091311; }
.setupcard { background-color: #1C212C; border-radius: 16px; }
.setupdisc { background-color: #151922; border: 1px solid #2A3140; border-radius: 13px; }
.setupdisc label { color: #CBD5E1; }
.setupdisc.done { background-color: #00C885; border-color: #00C885; }
.setupdisc.done image { color: #091311; }
.setupdisc.now { background-color: #E8552B; border-color: #E8552B; }
.setupdisc.now label { color: #FFFFFF; }
.setuptag { background-color: #242B3A; border: 1px solid #2A3140; border-radius: 9px; padding: 0 7px; }
.stepnum { background-color: #00C885; border-radius: 12px; min-width: 24px; min-height: 24px; }
.stepnum label { color: #091311; font-weight: 700; }
button.bigbtn { background-image: none; background-color: #00C885; color: #091311; border: none; box-shadow: none; border-radius: 12px; min-height: 44px; padding: 0 28px; font-size: 14px; font-weight: 700; }
button.bigbtn:hover { background-color: #1ED897; }
button.bigbtn label, button.bigbtn image { color: #091311; }
button.bigbtn.waiting { background-color: #2A3140; }
button.bigbtn.waiting label, button.bigbtn.waiting image { color: #64748B; }
button.bigquiet { font-size: 13px; color: #94A3B8; }
button.bigquiet label { color: #94A3B8; }
button.midbtn { min-height: 36px; border-radius: 10px; padding: 0 16px; font-size: 13px; font-weight: 700; }
button.outline.midbtn { border-color: #2A3140; }
.samplestage { background-color: #151922; border: 1px solid #2A3140; border-radius: 18px; }
.stage-dim { color: #94A3B8; }
.stage-ink { color: #F1F5F9; }
button.bigplay { min-height: 36px; border-radius: 18px; padding: 0 18px; font-size: 13px; }
button.bigplay image { color: #091311; }
button.choicecard { background-image: none; background-color: #1C212C; border: 1px solid #2A3140; box-shadow: none; border-radius: 16px; padding: 0; }
button.choicecard:hover { border-color: #00C885; }
.keycap { background-color: #151922; border: 1px solid #2A3140; border-bottom-width: 4px; border-radius: 10px; }
.topbar { background-color: #0F1218; border-radius: 17px 17px 0 0; }
.topbar-ink { color: #F1F5F9; }
.topbar-pill { background-color: #242B3A; border-radius: 10px; }
.topbar-ring { background-color: rgba(0,200,133,0.18); border: 1.5px solid #00C885; border-radius: 7px; }
"""


def install_css() -> None:
    settings = Gtk.Settings.get_default()
    if settings is not None:
        settings.set_property("gtk-application-prefer-dark-theme", True)
    provider = Gtk.CssProvider()
    provider.load_from_data(CSS)
    Gtk.StyleContext.add_provider_for_screen(Gdk.Screen.get_default(), provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)


def prefers_dark() -> bool:
    return True


def classes(widget, *names):
    ctx = widget.get_style_context()
    for n in names:
        for one in (n or "").split():
            ctx.add_class(one)
    return widget


DEFAULT_LANG = "zh-cn"


def pango_lang(code: str | None) -> str:
    c = (code or "").lower()
    if c.startswith("zh"):
        return "zh-tw" if ("tw" in c or "hant" in c or "hk" in c) else "zh-cn"
    return c.split("-")[0] or DEFAULT_LANG


def text(s: str, size: int = 13, cls: str = "ink", bold: bool = False, wrap: bool = True, selectable: bool = False,
         ellipsize: bool = True, width_chars: int = 40, lang: str | None = None) -> Gtk.Label:
    l = Gtk.Label()
    l.set_xalign(0)
    l.katydid_format = (size, pango_lang(lang) if lang else DEFAULT_LANG, bold)
    retext(l, s)
    classes(l, cls)
    if wrap:
        l.set_line_wrap(True)
        l.set_line_wrap_mode(Pango.WrapMode.WORD_CHAR)
        l.set_max_width_chars(width_chars)
    elif ellipsize:
        l.set_ellipsize(Pango.EllipsizeMode.END)
    l.set_selectable(selectable)
    return l


def retext(l: Gtk.Label, s: str) -> None:
    size, lang, bold = l.katydid_format
    l.set_markup('<span size="%d" lang="%s"%s>%s</span>' % (round(size * 768), lang, ' weight="bold"' if bold else "", esc(s)))


def marked(s: str, terms: list, size: int = 13, cls: str = "ink", current: bool = False, lang: str | None = None,
           width_chars: int = 40) -> Gtk.Label:
    from ..core.transcript_search import spans
    l = text(s, size, cls, lang=lang, width_chars=width_chars)
    merged = spans(s, terms)
    if not merged:
        return l
    mark = ' background="#E8552B" foreground="#FFFFFF"' if current else ' background="#FBE0D5"'
    out, at = [], 0
    for a, b in merged:
        out.append(esc(s[at:a]))
        out.append("<span%s>%s</span>" % (mark, esc(s[a:b])))
        at = b
    out.append(esc(s[at:]))
    size_, lang_, bold = l.katydid_format
    l.set_markup('<span size="%d" lang="%s"%s>%s</span>' % (round(size_ * 768), lang_, ' weight="bold"' if bold else "", "".join(out)))
    return l


def fixed(line, size: int = 13, cls: str = "ink", terms: list = (), current: bool = False, lang: str | None = None,
          width_chars: int = 40) -> Gtk.Label:
    from ..core.correction import apply
    if terms or not line.fixes:
        return marked(line.shown, list(terms), size, cls, current, lang=lang or line.srcLang, width_chars=width_chars)
    s, marks = apply(line.fixes, line.src)
    asks = []
    for f in line.fixes:
        if f.ask is True:
            i = s.find(f.from_)
            if i >= 0:
                asks.append((i, i + len(f.from_)))
    spans = sorted([(a, b, ' underline="single" underline_color="#9EA2AC"') for a, b in marks]
                   + [(a, b, ' background="#FBE0D5"') for a, b in asks])
    out, at = [], 0
    for a, b, attr in spans:
        if a < at:
            continue
        out.append(esc(s[at:a]))
        out.append("<span%s>%s</span>" % (attr, esc(s[a:b])))
        at = b
    out.append(esc(s[at:]))
    l = text(s, size, cls, lang=lang or line.srcLang, width_chars=width_chars)
    size_, lang_, bold = l.katydid_format
    l.set_markup('<span size="%d" lang="%s"%s>%s</span>' % (round(size_ * 768), lang_, ' weight="bold"' if bold else "", "".join(out)))
    return l


def fixed_words(items, on_revert) -> Gtk.Widget:
    from ..core.correction import label
    w = Wrap(6)
    for line_id, f in items:
        cf, ct = label(f)
        row = hbox(6)
        lab = Gtk.Label()
        lab.set_markup('<span size="%d"><span foreground="#6B7080">%s</span> %s <span foreground="#6B7080">→</span> %s</span>'
                       % (11 * 768, esc(L("听成")), esc(cf), esc(ct)))
        classes(lab, "ink")
        row.pack_start(lab, False, False, 0)
        b = Gtk.Button(label=L("改回"))
        classes(b, "fixlink")
        b.set_can_focus(False)
        b.connect("clicked", lambda *_a, i=line_id, f=f: on_revert(i, f))
        row.pack_start(b, False, False, 0)
        w.add(panel(pad(row, 3, 8), "fixchip"))
    return w


def soft_button(label: str, on_click, dark: bool = False) -> Gtk.Button:
    b = Gtk.Button(label=label)
    classes(b, "darkbtn" if dark else "softbtn")
    b.set_can_focus(False)
    b.connect("clicked", lambda *_: on_click())
    return b


def fix_toast(fixes, message: str) -> Gtk.Widget:
    row = hbox(14)
    row.pack_start(text(message, 13, "", wrap=False), True, True, 0)
    if fixes.can_undo:
        b = Gtk.Button(label=L("撤销"))
        classes(b, "undo")
        b.set_can_focus(False)
        b.connect("clicked", lambda *_: fixes.undo())
        row.pack_start(b, False, False, 0)
    box = panel(pad(row, 5, 6, 5, 14), "toast")
    box.set_halign(Gtk.Align.CENTER)
    return box


def helper(s: str) -> Gtk.Label:
    return text(s, 11, "tertiary")


def heading(s: str, size: int = 16) -> Gtk.Label:
    return text(s, size, "heading", bold=True)


def esc(s: str) -> str:
    return GLib.markup_escape_text(s)


def icon(name: str, px: int = 16) -> Gtk.Image:
    img = Gtk.Image.new_from_icon_name(name, Gtk.IconSize.BUTTON)
    img.set_pixel_size(px)
    return img


def button(label: str, on_click, style: str = "outline", icon_name: str | None = None) -> Gtk.Button:
    b = Gtk.Button()
    if icon_name:
        box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        box.pack_start(icon(icon_name, 16), False, False, 0)
        box.pack_start(Gtk.Label(label=label), False, False, 0)
        box.set_halign(Gtk.Align.CENTER)
        b.add(box)
    else:
        b.set_label(label)
    for s in style.split():
        classes(b, s)
    b.connect("clicked", lambda *_: on_click())
    return b


def icon_button(icon_name: str, tooltip: str, on_click, extra: str = "", px: int = 15, focus: bool = True) -> Gtk.Button:
    b = Gtk.Button()
    b.add(icon(icon_name, px))
    b.set_tooltip_text(tooltip)
    b.get_accessible().set_name(tooltip)
    classes(b, "iconbtn", extra)
    b.set_can_focus(focus)
    b.connect("clicked", lambda *_: on_click())
    return b


def link(label: str, on_click) -> Gtk.Button:
    b = Gtk.Button(label=label)
    classes(b, "quietbtn")
    b.set_relief(Gtk.ReliefStyle.NONE)
    b.connect("clicked", lambda *_: on_click())
    return b


def status_line(tone: str, s: str, action: str | None = None, on_action=None) -> Gtk.EventBox:
    row = hbox(8)
    d = Gtk.Box()
    d.set_size_request(6, 6)
    d.set_valign(Gtk.Align.CENTER)
    d.set_halign(Gtk.Align.CENTER)
    classes(d, "statusdot", tone)
    row.pack_start(d, False, False, 0)
    label = text(s, 12, "secondary", width_chars=24)
    label.set_valign(Gtk.Align.CENTER)
    row.pack_start(label, True, True, 0)
    if action:
        b = Gtk.Button()
        b.add(text(action, 12, "ink", bold=True, wrap=False, ellipsize=False))
        classes(b, "quietbtn", "statusaction")
        b.set_relief(Gtk.ReliefStyle.NONE)
        b.set_can_focus(False)
        b.set_valign(Gtk.Align.CENTER)
        b.connect("clicked", lambda *_: on_action())
        row.pack_end(b, False, False, 0)
    return panel(pad(row, 7, 12), "statusline")


def dot(live: bool) -> Gtk.Widget:
    d = Gtk.Box()
    d.set_size_request(9, 9)
    d.set_valign(Gtk.Align.CENTER)
    classes(d, "livedot" if live else "idledot")
    return d


def vbox(spacing: int = 0, *children) -> Gtk.Box:
    b = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=spacing)
    for c in children:
        b.pack_start(c, False, False, 0)
    return b


def hbox(spacing: int = 0, *children) -> Gtk.Box:
    b = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=spacing)
    for c in children:
        b.pack_start(c, False, False, 0)
    return b


def pad(widget, top: int, right: int | None = None, bottom: int | None = None, left: int | None = None):
    right = top if right is None else right
    bottom = top if bottom is None else bottom
    left = right if left is None else left
    widget.set_margin_top(top)
    widget.set_margin_end(right)
    widget.set_margin_bottom(bottom)
    widget.set_margin_start(left)
    return widget


def gap(widget, top: int):
    widget.set_margin_top(top)
    return widget


def clear(box: Gtk.Container) -> None:
    for c in box.get_children():
        box.remove(c)
        c.destroy()


def panel(widget, *cls) -> Gtk.EventBox:
    e = Gtk.EventBox()
    e.add(widget)
    classes(e, *cls)
    return e


def segmented(options, current, on_change) -> Gtk.Box:
    box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=0)
    classes(box, "segmented")
    buttons = {}
    lock = {"busy": False}

    def toggled(btn, value):
        if lock["busy"]:
            return
        lock["busy"] = True
        for v, b in buttons.items():
            b.set_active(v == value)
        lock["busy"] = False
        on_change(value)
    for value, label in options:
        b = Gtk.ToggleButton(label=label)
        b.set_active(value == current)
        b.connect("toggled", toggled, value)
        buttons[value] = b
        box.pack_start(b, False, False, 0)
    return box


def boxed(rows) -> Gtk.Widget:
    box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
    for i, r in enumerate(rows):
        if i:
            classes(r, "prow-top")
        box.pack_start(r, False, False, 0)
    return panel(box, "boxed")


def prow(title: str, control: Gtk.Widget | None = None, subtitle: str | None = None, title_widget=None,
         subtitle_widget=None) -> Gtk.Widget:
    row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=12)
    left = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=1)
    left.set_valign(Gtk.Align.CENTER)
    left.pack_start(title_widget or text(title, 13, "ink", wrap=False, ellipsize=False), False, False, 0)
    if subtitle_widget is not None:
        left.pack_start(subtitle_widget, False, False, 0)
    elif subtitle:
        left.pack_start(text(subtitle, 11, "tertiary", width_chars=50), False, False, 0)
    row.pack_start(left, True, True, 0)
    if control is not None:
        control.set_valign(Gtk.Align.CENTER)
        row.pack_end(control, False, False, 0)
    return panel(pad(row, 10, 14), "prow")


def icon_tile(icon_name: str, size: int = 64, glyph: int = 30, tone: str = "") -> Gtk.Widget:
    img = icon(icon_name, glyph)
    img.set_halign(Gtk.Align.CENTER)
    img.set_valign(Gtk.Align.CENTER)
    t = panel(img, "icon-tile", tone)
    t.set_size_request(size, size)
    t.set_halign(Gtk.Align.CENTER)
    t.set_valign(Gtk.Align.CENTER)
    return t


def breathing_dot(small: bool = False) -> Gtk.Widget:
    d = dot(True)
    if small:
        d.set_size_request(6, 6)
        classes(d, "small")
    classes(d, "breathing")
    return d


def ring_pixbuf(fraction: float, px: int = 26, track: str = "#3A3D45", color: str = "#E8552B"):
    from gi.repository import GdkPixbuf
    r = 11.75
    c = 2 * math.pi * r
    f = max(0.0, min(1.0, fraction))
    svg = ('<svg xmlns="http://www.w3.org/2000/svg" width="%d" height="%d" viewBox="0 0 26 26">'
           '<circle cx="13" cy="13" r="%.2f" fill="none" stroke="%s" stroke-width="2.5"/>'
           '<circle cx="13" cy="13" r="%.2f" fill="none" stroke="%s" stroke-width="2.5" stroke-linecap="round"'
           ' stroke-dasharray="%.2f %.2f" transform="rotate(-90 13 13)"%s/></svg>'
           % (px, px, r, track, r, color, c * f, c, "" if f > 0 else ' stroke-opacity="0"'))
    loader = GdkPixbuf.PixbufLoader.new_with_type("svg")
    loader.write(svg.encode())
    loader.close()
    return loader.get_pixbuf()


def place_tag(line) -> Gtk.Widget:
    room = line.via == "room"
    l = text(L("现场") if room else L("线上"), 10, "", wrap=False, ellipsize=False)
    pad(l, 0, 5)
    c = panel(l, "placetag", *(["room"] if room else []))
    c.set_valign(Gtk.Align.CENTER)
    c.set_tooltip_text(L("会议室的麦克风听到的") if room else L("电脑里放出来的"))
    return c


def me_tag() -> Gtk.Widget:
    pill = text(L("同传"), 10, "", wrap=False, ellipsize=False)
    pad(pill, 1, 5)
    p = panel(pill, "metag")
    p.set_valign(Gtk.Align.CENTER)
    box = hbox(5)
    box.set_halign(Gtk.Align.START)
    box.pack_start(text(L("你"), 11, "accent", bold=True, wrap=False, ellipsize=False), False, False, 0)
    box.pack_start(p, False, False, 0)
    box.set_tooltip_text(L("同声传译时说的，对方听到的是译文"))
    return box


def chip(s: str, now: bool = False) -> Gtk.Widget:
    l = text(s, 11, "", bold=True, wrap=False, ellipsize=False)
    if now:
        pad(l, 1, 6)
    c = panel(l, "chip", "now" if now else "time")
    c.set_valign(Gtk.Align.BASELINE)
    return c


class _Fraction(Gtk.Bin):
    def __init__(self, child: Gtk.Widget, fraction: float):
        super().__init__()
        self.fraction = fraction
        self.add(child)

    def do_size_allocate(self, a):
        self.set_allocation(a)
        r = Gdk.Rectangle()
        r.x, r.y, r.width, r.height = a.x, a.y, max(1, int(a.width * self.fraction)), a.height
        self.get_child().size_allocate(r)


class Wrap(Gtk.Fixed):
    def __init__(self, spacing: int = 6):
        super().__init__()
        self.spacing = spacing

    def _lines(self, width: int):
        lines, row, x, h = [], [], 0, 0
        for c in self.get_children():
            if not c.get_visible():
                continue
            w = c.get_preferred_width()[1]
            ch = c.get_preferred_height_for_width(w)[1]
            if row and x + w > width:
                lines.append((h, row))
                row, x, h = [], 0, 0
            row.append((c, x, w, ch))
            x += w + self.spacing
            h = max(h, ch)
        if row:
            lines.append((h, row))
        return lines

    def do_get_request_mode(self):
        return Gtk.SizeRequestMode.HEIGHT_FOR_WIDTH

    def do_get_preferred_width(self):
        ws = [c.get_preferred_width()[1] for c in self.get_children() if c.get_visible()]
        return max(ws, default=0), sum(ws) + self.spacing * max(0, len(ws) - 1)

    def do_get_preferred_height_for_width(self, width):
        lines = self._lines(width)
        h = sum(lh for lh, _ in lines) + self.spacing * max(0, len(lines) - 1)
        return h, h

    def do_get_preferred_height(self):
        return self.do_get_preferred_height_for_width(self.do_get_preferred_width()[1])

    def do_size_allocate(self, a):
        self.set_allocation(a)
        y = a.y
        for lh, row in self._lines(a.width):
            for c, x, w, h in row:
                r = Gdk.Rectangle()
                r.x, r.y, r.width, r.height = a.x + x, y + (lh - h) // 2, min(w, a.width), h
                c.size_allocate(r)
            y += lh + self.spacing


def skeleton(fraction: float = 1.0, height: int = 12) -> Gtk.Widget:
    bar = Gtk.Box()
    bar.set_size_request(-1, height)
    classes(bar, "skeleton", "thin" if height < 10 else "")
    return _Fraction(bar, fraction)


def sound_bars() -> Gtk.Widget:
    row = hbox(3)
    for i in range(4):
        b = Gtk.Box()
        classes(b, "soundbar", "b%d" % i if i else "")
        row.pack_start(b, False, False, 0)
    row.set_valign(Gtk.Align.CENTER)
    return row


class Toasts:
    def __init__(self, overlay: Gtk.Overlay):
        self.revealer = Gtk.Revealer()
        self.revealer.set_transition_type(Gtk.RevealerTransitionType.SLIDE_UP)
        self.revealer.set_halign(Gtk.Align.CENTER)
        self.revealer.set_valign(Gtk.Align.END)
        self.revealer.set_margin_bottom(24)
        overlay.add_overlay(self.revealer)
        self._timer = None
        self._expire = None

    def show(self, message: str, action: str | None = None, on_action=None, on_timeout=None, seconds: int = 5) -> None:
        self.dismiss(run_timeout=True)
        row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=14)
        row.pack_start(text(message, 13, "", wrap=False), False, False, 0)
        if action:
            def act(*_):
                self._expire = None
                self.dismiss(run_timeout=False)
                if on_action:
                    on_action()
            b = Gtk.Button(label=action)
            b.connect("clicked", act)
            row.pack_start(b, False, False, 0)
        box = panel(pad(row, 5, 5, 5, 14), "toast")
        for c in self.revealer.get_children():
            self.revealer.remove(c)
        self.revealer.add(box)
        box.show_all()
        self.revealer.set_reveal_child(True)
        self._expire = on_timeout
        self._timer = GLib.timeout_add_seconds(seconds, self._timed_out)

    def _timed_out(self):
        self._timer = None
        self.dismiss(run_timeout=True)
        return False

    def dismiss(self, run_timeout: bool = True) -> None:
        if self._timer is not None:
            GLib.source_remove(self._timer)
            self._timer = None
        expire, self._expire = self._expire, None
        self.revealer.set_reveal_child(False)
        if run_timeout and expire:
            expire()


def loudness(rms: float) -> float:
    return 0.0 if rms <= 0 else max(0.0, min(1.0, (20 * math.log10(rms) + 50) / 50))


def no_wheel(combo: Gtk.ComboBox, scroll: Gtk.ScrolledWindow) -> None:
    def wheel(_w, event):
        adj = scroll.get_vadjustment()
        ok, _dx, dy = event.get_scroll_deltas()
        if not ok:
            dy = {Gdk.ScrollDirection.UP: -1, Gdk.ScrollDirection.DOWN: 1}.get(event.direction, 0)
        adj.set_value(adj.get_value() + dy * 60)
        return True
    combo.connect("scroll-event", wheel)
