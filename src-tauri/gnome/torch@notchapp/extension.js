import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GdkPixbuf from 'gi://GdkPixbuf';
import GLib from 'gi://GLib';
import St from 'gi://St';
import Meta from 'gi://Meta';
import * as DND from 'resource:///org/gnome/shell/ui/dnd.js';
import {Extension, InjectionManager} from 'resource:///org/gnome/shell/extensions/extension.js';
import {getMixerControl} from 'resource:///org/gnome/shell/ui/status/volume.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import * as MessageTray from 'resource:///org/gnome/shell/ui/messageTray.js';

const path = '/org/gnome/Shell/Extensions/Torch';
const iface = 'org.gnome.Shell.Extensions.Torch';
const xml = `<node><interface name="${iface}">
<method name="Attach"><arg type="b" direction="in"/><arg type="u" direction="in"/><arg type="u" direction="in"/><arg type="b" direction="in"/></method>
<method name="Geometry"><arg type="u" direction="in"/><arg type="u" direction="in"/><arg type="b" direction="in"/></method>
<method name="Notifications"><arg type="s" direction="in"/><arg type="au" direction="in"/><arg type="s" direction="out"/></method>
<signal name="Event"><arg type="s"/><arg type="s"/></signal>
</interface></node>`;

export default class Torch extends Extension {
    enable() {
        this._injections = new InjectionManager();
        this._service = Gio.DBusExportedObject.wrapJSObject(xml, this);
        this._service.export(Gio.DBus.session, path);
        this._name = Gio.bus_own_name_on_connection(Gio.DBus.session, iface, Gio.BusNameOwnerFlags.NONE, null, null);
        this._ids = new WeakMap();
        this._nextId = 1;
    }

    async AttachAsync([notifications, width, height, open], invocation) {
        try {
            const owner = invocation.get_sender();
            const reply = await Gio.DBus.session.call('org.freedesktop.DBus', '/org/freedesktop/DBus',
                'org.freedesktop.DBus', 'GetConnectionUnixProcessID', new GLib.Variant('(s)', [owner]),
                new GLib.VariantType('(u)'), Gio.DBusCallFlags.NONE, 2000, null);
            const [pid] = reply.deepUnpack();
            const actor = global.get_window_actors().find(a => a.meta_window.get_pid() === pid &&
                a.meta_window.get_title() === 'NotchApp' && a.meta_window.get_wm_class()?.toLowerCase() === 'notch-app');
            if (!this._service || !actor || !actor.get_first_child() || (this._owner && owner !== this._owner))
                throw new Error('Jendela utama Torch belum tersedia.');
            if (!this._owner) {
                this._owner = owner;
                this._actor = actor;
                this._notifications = notifications;
                this._watch = Gio.bus_watch_name_on_connection(Gio.DBus.session, owner, Gio.BusNameWatcherFlags.NONE, null, () => this._detach());
                this._build();
            }
            this._geometry(width, height, open);
            invocation.return_value(null);
        } catch (e) {
            if (this._owner === invocation.get_sender()) this._detach();
            invocation.return_dbus_error(iface + '.Unavailable', e.message);
        }
    }

    GeometryAsync([width, height, open], invocation) {
        if (this._owner !== invocation.get_sender())
            return invocation.return_dbus_error(iface + '.Denied', 'Torch belum terhubung.');
        this._geometry(width, height, open);
        invocation.return_value(null);
    }

    _event(name, value) {
        if (this._owner)
            Gio.DBus.session.emit_signal(this._owner, path, iface, 'Event',
                new GLib.Variant('(ss)', [name, JSON.stringify(value)]));
    }

    _build() {
        this._signals = [];
        this._connect(this._actor, 'destroy', () => this._detach());
        this._connect(this._actor.meta_window, 'position-changed', () => this._place());
        this._button = new St.Button({reactive: true, can_focus: true, accessible_name: 'Torch',
            button_mask: St.ButtonMask.PRIMARY | St.ButtonMask.SECONDARY, clip_to_allocation: true});
        this._button.connect('clicked', (_button, number) => {
            if (number === 3) return this._event('notch-context', null);
            if (!this._open) {
                if (Main.overview.visible) Main.overview.hide();
                return this._event('notch-press', null);
            }
            const [x, y] = global.get_pointer();
            const [left, top] = this._button.get_transformed_position();
            this._event('notch-panel-click', {dx: (x - left - this._button.width / 2) / this._scale, y: (y - top) / this._scale});
        });
        this._button.connect('enter-event', () => { this._revealed = true; this._place(); return Clutter.EVENT_PROPAGATE; });
        this._button.connect('leave-event', () => { this._revealed = false; this._place(); return Clutter.EVENT_PROPAGATE; });
        this._container = new Clutter.Actor({layout_manager: new Clutter.FixedLayout()});
        // Mirror only the strip covered by GNOME's panel. The native surface
        // below it stays visible and interactive throughout both springs.
        this._container.reactive = false;
        this._button._delegate = {handleDragOver: source => {
            if (source === Main.xdndHandler && !this._open &&
                global.display.get_selection().get_mimetypes(Meta.SelectionType.SELECTION_DND)?.includes('text/uri-list'))
                this._event('tray-drag-hover', true);
            return DND.DragMotionResult.CONTINUE;
        }};
        this._clone = new Clutter.Clone({source: this._actor.get_first_child(), reactive: false});
        this._container.add_child(this._clone);
        Main.layoutManager.addChrome(this._container, {affectsStruts: false, trackFullscreen: false});
        Main.layoutManager.addChrome(this._button, {affectsStruts: false, trackFullscreen: false});
        for (const [object, signal] of [[Main.layoutManager, 'monitors-changed'], [Main.layoutManager.panelBox, 'notify::height'],
            [Main.overview, 'showing'], [Main.overview, 'hidden'], [Main.layoutManager.panelBox, 'notify::visible'], [Main.sessionMode, 'updated'],
            [global.display, 'in-fullscreen-changed']])
            this._connect(object, signal, () => this._place());
        this._connect(global.stage, 'captured-event', (_stage, event) => {
            if (this._open && [Clutter.EventType.BUTTON_PRESS, Clutter.EventType.TOUCH_BEGIN].includes(event.type())) {
                const [x, y] = event.get_coords();
                this._closeOutside(x, y);
            }
            return Clutter.EVENT_PROPAGATE;
        });
        this._volumeAndBrightness();
        if (this._notifications) this._watchInbox();
    }

    _connect(object, signal, callback) {
        this._signals.push([object, object.connect(signal, callback)]);
    }

    _geometry(width, height, open) {
        this._width = Math.max(1, Math.min(800, width));
        this._height = Math.max(1, Math.min(320, height));
        const opening = open && !this._open;
        this._open = open;
        if (opening) this._watchOutsideClicks();
        if (!open && this._outsideWatch) {
            GLib.source_remove(this._outsideWatch);
            this._outsideWatch = 0;
        }
        this._place();
    }

    _closeOutside(x, y) {
        if (!this._open || !this._actor || Main.sessionMode.isLocked) return;
        const frame = this._actor.meta_window.get_frame_rect();
        const width = this._width * this._scale;
        const left = frame.x + (frame.width - width) / 2;
        if (x < left || x >= left + width || y < frame.y || y >= frame.y + this._height * this._scale)
            this._event('notch-click-outside', null);
    }

    _watchOutsideClicks() {
        if (this._outsideWatch) return;
        const buttons = Clutter.ModifierType.BUTTON1_MASK | Clutter.ModifierType.BUTTON2_MASK | Clutter.ModifierType.BUTTON3_MASK;
        let previous = global.get_pointer()[2] & buttons;
        // Client surfaces can receive presses without changing keyboard focus.
        // Sample only while expanded and leave every press with its target.
        this._outsideWatch = GLib.timeout_add(GLib.PRIORITY_DEFAULT, 32, () => {
            const [x, y, modifiers] = global.get_pointer();
            const pressed = modifiers & buttons;
            if (pressed & ~previous) this._closeOutside(x, y);
            previous = pressed;
            return GLib.SOURCE_CONTINUE;
        });
    }

    _place() {
        const monitor = Main.layoutManager.primaryMonitor;
        if (!this._actor || !monitor || !this._width) return;
        const panel = Main.layoutManager.panelBox;
        const frame = this._actor.meta_window.get_frame_rect();
        const x = monitor.x + Math.round((monitor.width - frame.width) / 2);
        if (frame.x !== x || frame.y !== monitor.y)
            this._actor.meta_window.move_frame(true, x, monitor.y);
        this._scale = St.ThemeContext.get_for_stage(global.stage).scale_factor;
        const fullscreen = global.display.get_monitor_in_fullscreen(monitor.index);
        const hidden = fullscreen && !this._open && !this._revealed && this._height <= 34;
        const width = Math.min(monitor.width, Math.round(this._width * this._scale));
        const height = hidden ? 1 : Math.max(1, Math.min(panel.height, Math.round(this._height * this._scale)));
        this._button.set_position(monitor.x + Math.round((monitor.width - width) / 2), monitor.y);
        this._button.set_size(width, height);
        this._container.set_position(x, monitor.y);
        this._container.set_size(this._actor.width, this._actor.height);
        this._container.set_clip(0, 0, this._actor.width, panel.height);
        this._clone.set_position(0, 0);
        this._clone.visible = !hidden;
        this._button.visible = !Main.sessionMode.isLocked && (!Main.overview.visible || panel.visible || this._height > 34);
        this._container.visible = this._button.visible;
        this._actor.opacity = hidden ? 0 : 255;
    }

    _volumeAndBrightness() {
        const extension = this;
        this._mediaWatch = Gio.bus_watch_name(Gio.BusType.SESSION, 'org.gnome.SettingsDaemon.MediaKeys', Gio.BusNameWatcherFlags.NONE,
            (_bus, _name, owner) => { this._mediaOwner = owner; }, () => { this._mediaOwner = null; });
        this._injections.overrideMethod(Main.shellDBusService, '_emitAcceleratorActivated', original => function (action, device, time) {
            if (extension._button?.visible && extension._mediaOwner && this._grabbedAccelerators.get(action) === extension._mediaOwner) {
                const event = Clutter.get_current_event();
                if (event?.type() === Clutter.EventType.KEY_PRESS && extension._volumeKey(event)) return;
            }
            return original.call(this, action, device, time);
        });
        this._injections.overrideMethod(Main.osdWindowManager, '_showOsdWindow', original => function (monitor, icon, label, level, max) {
            const names = icon?.get_names?.() ?? [];
            if (extension._owner && !Main.sessionMode.isLocked && typeof level === 'number') {
                if (names.some(n => n.startsWith('audio-volume-'))) {
                    extension._event('hud-volume', {level, muted: names.some(n => n.includes('muted')), failed: false, limited: false});
                    return;
                }
                if (names.some(n => n.includes('display-brightness'))) {
                    extension._event('hud-brightness', Math.round(level * 100));
                    return;
                }
            }
            return original.call(this, monitor, icon, label, level, max);
        });
    }

    _volumeKey(event) {
        const key = event.get_key_symbol();
        if (![Clutter.KEY_AudioRaiseVolume, Clutter.KEY_AudioLowerVolume, Clutter.KEY_AudioMute].includes(key)) return false;
        const modifiers = event.get_state();
        if (modifiers & (Clutter.ModifierType.MOD1_MASK | Clutter.ModifierType.CONTROL_MASK | Clutter.ModifierType.SUPER_MASK)) return false;
        const control = getMixerControl();
        const sink = control.get_default_sink();
        if (!sink) return false;
        const max = control.get_vol_max_norm();
        const current = Math.max(0, Math.min(64, Math.round(sink.volume * 64 / max)));
        const direction = key === Clutter.KEY_AudioRaiseVolume ? 1 : -1;
        const muteKey = key === Clutter.KEY_AudioMute;
        const muted = muteKey && !sink.is_muted;
        const step = modifiers & Clutter.ModifierType.SHIFT_MASK ? 1 : 4;
        const next = muteKey ? (!muted && !current ? 16 : current) : Math.max(0, Math.min(64, current + step * direction));
        let failed = false;
        if ((!muteKey || next !== current) && sink.set_volume(Math.round(next * max / 64)))
            failed = !sink.push_volume();
        if (sink.is_muted !== muted) failed = !sink.change_is_muted(muted) || failed;
        this._event('hud-volume', {level: sink.volume / max, muted: failed ? sink.is_muted : muted,
            limited: !muteKey && next === current, failed});
        return true;
    }

    _watchInbox() {
        this._sources = new Map();
        const refresh = () => {
            if (!this._refresh) this._refresh = GLib.idle_add(GLib.PRIORITY_DEFAULT_IDLE, () => {
                this._refresh = 0;
                this._event('notifications-state', this._snapshot());
                return GLib.SOURCE_REMOVE;
            });
        };
        this._refreshInbox = refresh;
        this._images = new WeakMap();
        this._theme = new St.IconTheme();
        const add = source => {
            if (this._sources.has(source)) return;
            this._sources.set(source, ['notification-added', 'notification-removed', 'notification-request-banner'].map(s => source.connect(s, refresh)));
        };
        for (const source of Main.messageTray.getSources()) add(source);
        this._connect(Main.messageTray, 'source-added', (_tray, source) => { add(source); refresh(); });
        this._connect(Main.messageTray, 'source-removed', (_tray, source) => {
            for (const id of this._sources.get(source) ?? []) source.disconnect(id);
            this._sources.delete(source);
            refresh();
        });
        const extension = this;
        this._injections.overrideMethod(MessageTray.Source.prototype, 'emit', original => function (name, ...args) {
            if (name === 'notification-request-banner' && extension._owner && !Main.sessionMode.isLocked) {
                refresh();
                return;
            }
            return original.call(this, name, ...args);
        });
    }

    _entries() {
        return Main.messageTray.getSources().flatMap(s => s.notifications.map(n => {
            if (!this._ids.has(n)) this._ids.set(n, this._nextId++);
            return [this._ids.get(n), s, n];
        }));
    }

    _image(icon) {
        if (!icon || (icon instanceof Gio.FileIcon && !icon.get_file().is_native())) return null;
        const cache = this._images;
        if (cache.has(icon)) return cache.get(icon);
        cache.set(icon, null);
        const encode = pixbuf => {
            if (!pixbuf || !this._owner || this._images !== cache) return;
            const small = pixbuf.width > 64 || pixbuf.height > 64
                ? pixbuf.scale_simple(64, 64, GdkPixbuf.InterpType.BILINEAR) : pixbuf;
            const [ok, bytes] = small.save_to_bufferv('png', [], []);
            if (ok && bytes.length <= 96 * 1024) {
                cache.set(icon, 'data:image/png;base64,' + GLib.base64_encode(bytes));
                this._refreshInbox();
            }
        };
        if (icon instanceof GdkPixbuf.Pixbuf) {
            encode(icon);
        } else {
            const info = this._theme.lookup_by_gicon(icon, 48, St.IconLookupFlags.FORCE_SIZE);
            info?.load_icon_async(null, (source, result) => {
                try { encode(source.load_icon_finish(result)); } catch { /* Missing themed icon. */ }
            });
        }
        return cache.get(icon);
    }

    _snapshot() {
        const items = this._entries().map(([id, s, n]) => ({
            id, appId: s.app?.get_id?.() || s.title, appName: s.title, title: n.title ?? '', body: n.body ?? '',
            icon: this._image(s.gicon), avatar: this._image(n.gicon),
            createdAtMs: n.datetime.to_unix() * 1000 + Math.floor(n.datetime.get_microsecond() / 1000),
            silent: !s.policy.showBanners && n.urgency !== MessageTray.Urgency.CRITICAL || n.urgency === MessageTray.Urgency.LOW,
        })).sort((a, b) => b.createdAtMs - a.createdAtMs).slice(0, 100);
        return {items, access: 'allowed', revision: GLib.get_monotonic_time(), updatedAtMs: Date.now(), message: ''};
    }

    NotificationsAsync([action, ids], invocation) {
        if (invocation.get_sender() !== this._owner || !this._notifications || Main.sessionMode.isLocked)
            return invocation.return_dbus_error(iface + '.Denied', 'Akses notifikasi tidak tersedia.');
        for (const [id, , n] of this._entries()) {
            if (!ids.includes(id)) continue;
            if (action === 'open') n.activate();
            if (action === 'dismiss') n.destroy(MessageTray.NotificationDestroyedReason.DISMISSED);
        }
        invocation.return_value(new GLib.Variant('(s)', [JSON.stringify(this._snapshot())]));
    }

    _detach() {
        if (!this._owner) return;
        this._owner = null;
        if (this._outsideWatch) { GLib.source_remove(this._outsideWatch); this._outsideWatch = 0; }
        if (this._refresh) { GLib.source_remove(this._refresh); this._refresh = 0; }
        this._injections.clear();
        if (this._mediaWatch) { Gio.bus_unwatch_name(this._mediaWatch); this._mediaWatch = 0; }
        this._mediaOwner = null;
        for (const [s, ids] of this._sources ?? []) for (const id of ids) s.disconnect(id);
        this._sources = null;
        this._theme = null;
        this._images = null;
        this._refreshInbox = null;
        for (const [o, id] of this._signals ?? []) o.disconnect(id);
        this._signals = [];
        if (this._watch) { Gio.bus_unwatch_name(this._watch); this._watch = 0; }
        if (this._actor) this._actor.opacity = 255;
        this._actor = null;
        if (this._container) Main.layoutManager.removeChrome(this._container);
        this._container?.destroy();
        this._button?.destroy();
        this._button = null;
        this._clone = null;
        this._container = null;
        this._width = 0;
        this._revealed = false;
    }

    disable() {
        this._detach();
        this._service.unexport();
        this._service = null;
        Gio.bus_unown_name(this._name);
    }
}
