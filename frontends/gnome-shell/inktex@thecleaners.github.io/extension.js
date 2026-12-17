// InkTeX drawing pad for GNOME Shell.
//
// The pad is shell chrome, like the on-screen keyboard: it never takes key
// focus, so the application keeps typing focus while the user draws. Only
// drawing lives here. The ink, recognition and commits belong to
// `inktex-pad --shell` (org.inktex.Ink1), which D-Bus starts on first use;
// the strokes drawn come back from it, so it holds the only copy.
//
// `inktex-pad` asks for the pad through org.inktex.Shell1.Show, so the same
// command opens it on every desktop.
//
// Inserting a formula closes the pad, unless the pin keeps it open for
// more (inktex-pad decides, and remembers the pin); either way the canvas
// glows green for a moment. While shown, full-screen windows are composited
// rather than sent straight to the display, so the pad shows over them.
//
// The grip along the top moves the pad and the corner at the bottom right
// resizes its canvas; `inktex-pad --shell` applies the rules (staying on
// the monitor, size limits) and remembers where the pad was left.
//
// A chosen formula goes to the InkTeX IBus engine when it is the input
// source. Otherwise the extension inserts it through the shell's own input
// method, as the on-screen keyboard does, so the pad works whatever the
// input source; with no text field to take it, it goes to the clipboard.
//
// A pen's eraser end, or a side button held (a mouse's right or middle
// button), draws an eraser path: inktex-pad erases what it touches, or,
// if the settings say side buttons do not erase, takes it as ink.
//
// While the pad has ink, its undo shortcut (a setting, Ctrl+Z by default)
// undoes the last stroke: the extension holds the key only then, so with
// an empty pad the application gets it.
//
// With Shift, a click or a pick key takes a candidate as an image, drawn
// by inktex-pad: the extension puts the PNG on the clipboard and, if the
// settings say so, pastes it with Ctrl+V from a virtual keyboard, as the
// on-screen keyboard types. Control and Shift only copies it. While Shift
// is held, a small icon on each candidate says so.

import Cairo from 'cairo';
import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import Pango from 'gi://Pango';
import Shell from 'gi://Shell';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

const CANVAS_WIDTH = 640;
const CANVAS_HEIGHT = 220;

const INK_NAME = 'org.inktex.Ink';
const INK_PATH = '/org/inktex/Ink1';
const INK_IFACE = 'org.inktex.Ink1';

const SHELL_NAME = 'org.inktex.Shell';
const SHELL_PATH = '/org/inktex/Shell1';
const SHELL_IFACE_XML = `
<node>
  <interface name="org.inktex.Shell1">
    <method name="Show"/>
    <method name="Hide"/>
  </interface>
</node>`;

/** How long the pointer rests on a button before its tooltip shows. */
const TOOLTIP_DELAY_MS = 500;

const STATUS_TEXT = {
    empty: 'Draw a formula',
    recognizing: 'Recognizing…',
    ready: 'Click a candidate to insert it',
};

// Point pressure when the device reports none (inktex-core's NO_PRESSURE).
const NO_PRESSURE = -1;

const DEBUG = GLib.getenv('INKTEX_DEBUG') !== null;

const BUTTONS = Clutter.ModifierType.BUTTON1_MASK | Clutter.ModifierType.BUTTON2_MASK |
    Clutter.ModifierType.BUTTON3_MASK;

// The glow after an insert, and the pad's fade on closing, in ms.
const GLOW_MS = 500;
const FADE_MS = 250;

// inktex-core's erase::ERASER_RADIUS: how close an eraser path takes ink.
const ERASER_RADIUS = 8;

/** How far in from each side of the canvas the pointer is reported. */
const EDGE_REPORT = 0.15;

/** Modifier bits as Ink1.SetHeld takes them. */
function heldBits(mods) {
    return (mods & Clutter.ModifierType.SHIFT_MASK ? 1 : 0) |
        (mods & Clutter.ModifierType.CONTROL_MASK ? 2 : 0) |
        (mods & Clutter.ModifierType.MOD1_MASK ? 4 : 0) |
        (mods & (Clutter.ModifierType.SUPER_MASK | Clutter.ModifierType.MOD4_MASK) ? 8 : 0);
}

/** Whether the pan key (Ink1.GetView: alt, super or none) is among `mods`. */
function panKeyHeld(panKey, mods) {
    if (panKey === 'alt')
        return (mods & Clutter.ModifierType.MOD1_MASK) !== 0;
    if (panKey === 'super')
        return (mods & (Clutter.ModifierType.SUPER_MASK | Clutter.ModifierType.MOD4_MASK)) !== 0;
    return false;
}

/** A call to inktex-pad that asks for no answer (they stay in order). */
function tellInk(method, params) {
    Gio.DBus.session.call(INK_NAME, INK_PATH, INK_IFACE, method, params, null,
        Gio.DBusCallFlags.NO_AUTO_START, -1, null, null);
}

function polyline(cr, points) {
    if (points.length === 0)
        return;
    const [x0, y0] = points[0];
    cr.moveTo(x0, y0);
    if (points.length === 1)
        cr.lineTo(x0 + 0.1, y0);
    for (const [x, y] of points.slice(1))
        cr.lineTo(x, y);
    cr.stroke();
}

function debug(message) {
    if (DEBUG)
        console.log(`inktex-shell: ${message}`);
}

/** Calls org.inktex.Ink1, starting inktex-pad --shell if needed. */
function callInk(method, params = null, replyType = null) {
    return new Promise((resolve, reject) => {
        Gio.DBus.session.call(INK_NAME, INK_PATH, INK_IFACE, method, params,
            replyType ? new GLib.VariantType(replyType) : null,
            Gio.DBusCallFlags.NONE, -1, null, (conn, res) => {
                try {
                    resolve(conn.call_finish(res));
                } catch (e) {
                    reject(e);
                }
            });
    });
}

/** Waits up to `ms` for a text field to have the keyboard. */
function textFieldFocused(ms) {
    return new Promise(resolve => {
        const until = GLib.get_monotonic_time() + ms * 1000;
        GLib.timeout_add(GLib.PRIORITY_DEFAULT, 20, () => {
            if (Main.inputMethod.currentFocus || GLib.get_monotonic_time() > until) {
                resolve();
                return GLib.SOURCE_REMOVE;
            }
            return GLib.SOURCE_CONTINUE;
        });
    });
}

/**
 * A candidate as it reads, its LaTeX underneath when that differs, and the
 * key that inserts it, if one does.
 */
/** The icon on candidates while Shift picks them as images. */
const PICK_ICONS = {image: 'image-x-generic-symbolic', 'copy image': 'edit-copy-symbolic'};

/** How often Shift and Control are looked at, while they matter. */
const MODIFIER_POLL_MS = 100;

/** The badge's icon for this way of picking; invisible for text. */
function showPick(badge, pick) {
    badge.icon_name = PICK_ICONS[pick] ?? PICK_ICONS.image;
    badge.opacity = pick ? 255 : 0;
}

/** The descendant of `actor` with this name. */
function findNamed(actor, name) {
    for (const child of actor.get_children()) {
        if (child.name === name)
            return child;
        const found = findNamed(child, name);
        if (found)
            return found;
    }
    return null;
}

function candidateLabel(shown, latex, key = null, pick = '') {
    const outer = new St.BoxLayout({style_class: 'inktex-row'});
    if (key) {
        outer.add_child(new St.Label({
            name: 'key',
            style_class: 'inktex-key',
            text: key,
            y_align: Clutter.ActorAlign.START,
        }));
    }
    // Always there, shown or not, so the button keeps its size.
    const badge = new St.Icon({
        name: 'pick',
        style_class: 'inktex-pick',
        y_align: Clutter.ActorAlign.START,
    });
    showPick(badge, pick);
    outer.add_child(badge);
    const box = new St.BoxLayout({orientation: Clutter.Orientation.VERTICAL});
    // A long candidate is cut short, so the row keeps the canvas's width.
    const label = (style, text) => {
        const l = new St.Label({style_class: style, text});
        l.clutter_text.ellipsize = Pango.EllipsizeMode.END;
        return l;
    };
    box.add_child(label('inktex-preview', shown));
    if (shown !== latex)
        box.add_child(label('inktex-latex', latex));
    outer.add_child(box);
    return outer;
}

class Pad {
    constructor() {
        this._strokes = [];
        this._current = null;
        this._t0 = null;
        this._signal = 0;

        this.actor = new St.BoxLayout({
            style_class: 'inktex-pad',
            orientation: Clutter.Orientation.VERTICAL,
            reactive: true,
            visible: false,
        });
        this._canvas = new St.DrawingArea({
            style_class: 'inktex-canvas',
            reactive: true,
            width: CANVAS_WIDTH,
            height: CANVAS_HEIGHT,
        });
        // [left, top, canvas width, canvas height] on the monitor, once known.
        this._placement = null;
        this._drag = null;
        this._grip = new St.BoxLayout({
            name: 'grip',
            style_class: 'inktex-grip',
            reactive: true,
            x_expand: true,
        });
        this._grip.add_child(new St.Icon({
            icon_name: 'list-drag-handle-symbolic',
            icon_size: 16,
            x_expand: true,
        }));
        this._grip.connect('button-press-event', (_a, e) => this._startDrag('move', e));
        this._resize = new St.Label({
            name: 'resize',
            style_class: 'inktex-resize',
            text: '◢',
            reactive: true,
            y_align: Clutter.ActorAlign.END,
        });
        this._resize.connect('button-press-event', (_a, e) => this._startDrag('resize', e));
        this._canvas.connect('repaint', area => this._draw(area));
        this._canvas.connect('button-press-event', (_a, e) => this._press(e));
        this._canvas.connect('motion-event', (_a, e) => this._motion(e));
        this._canvas.connect('button-release-event', (_a, e) => this._release(e));
        this._canvas.connect('touch-event', (_a, e) => this._touch(e));
        this._canvas.connect('leave-event', () => this._leave());
        // The part of the ink the canvas shows (its corner in the
        // document) and the lean on an edge, as inktex-pad says (View);
        // the pan key; whether a drag pans; whether the touching pen slid
        // the view (it draws no more).
        this._view = [0, 0];
        this._leaning = {edge: '', glow: 0, sliding: false};
        this._panKey = 'alt';
        this._panning = false;
        this._leanedStroke = false;
        this._viewSignal = 0;
        this._keymapSignal = 0;
        // The keys inktex-pad says to hold ([accelerator, action] pairs),
        // and the ones held: action id -> [accelerator, action].
        this._keys = [];
        this._held = new Map();
        this._penAt = null;
        this._penStroke = null;
        this._penErasing = false;
        this._penSignal = 0;
        this._penNoticeSignal = 0;
        this._penNotice = '';
        this._lastStatus = 'empty';
        this._shown = 0;
        // Whether inktex-pad can draw images, and how a click picks now
        // ('', 'image' or 'copy image').
        this._images = false;
        this._pick = '';
        this._modifierPoll = 0;
        this._eraser = null;
        this._acceleratorId = global.display.connect('accelerator-activated',
            (_d, id) => {
                const held = this._held.get(id);
                if (held)
                    this._keyPressed(...held);
            });

        this._candidates = new St.BoxLayout({style_class: 'inktex-row'});
        this._status = new St.Label({
            style_class: 'inktex-status',
            text: STATUS_TEXT.empty,
            x_expand: true,
            y_align: Clutter.ActorAlign.CENTER,
        });
        // A candidate's LaTeX, being corrected: in place of the candidates.
        this._editor = new St.Entry({
            name: 'editor',
            style_class: 'inktex-editor',
            x_expand: true,
            can_focus: true,
            visible: false,
        });
        this._editor.clutter_text.connect('activate', () => this._finishCorrecting(true));
        this._editor.clutter_text.connect('key-press-event', (_a, event) => {
            if (event.get_key_symbol() !== Clutter.KEY_Escape)
                return Clutter.EVENT_PROPAGATE;
            this._finishCorrecting(false);
            return Clutter.EVENT_STOP;
        });
        this._editing = null;
        this._grab = null;
        const tools = new St.BoxLayout({style_class: 'inktex-row'});
        tools.add_child(this._status);
        this._correct = this._tool('document-edit-symbolic', () => this._startCorrecting(0));
        this._correct.name = 'correct';
        this._correct.reactive = false;
        tools.add_child(this._correct);
        tools.add_child(this._tool('edit-undo-symbolic', () => callInk('Undo').catch(e => this._failed(e)), 'undo'));
        this._clear = this._tool('edit-clear-all-symbolic', () => callInk('Clear').catch(e => this._failed(e)), 'clear');
        tools.add_child(this._clear);
        this._pin = new St.Button({
            name: 'pin',
            style_class: 'button inktex-pin',
            can_focus: false,
            toggle_mode: true,
            child: new St.Icon({icon_name: 'view-pin-symbolic', icon_size: 16}),
        });
        this._pin.connect('clicked', () => {
            callInk('SetPinned', new GLib.Variant('(b)', [this._pin.checked]))
                .catch(e => this._failed(e));
        });
        tools.add_child(this._pin);
        this._large = new St.Button({
            name: 'large',
            style_class: 'button inktex-pin',
            can_focus: false,
            toggle_mode: true,
            child: new St.Icon({icon_name: 'view-fullscreen-symbolic', icon_size: 16}),
        });
        this._large.connect('clicked', () => this._setLarge(this._large.checked));
        tools.add_child(this._large);
        tools.add_child(this._tool('window-close-symbolic', () => this.hide(), 'close'));
        tools.add_child(this._resize);
        // Tooltips: what each button does, and its key (from inktex-pad).
        this._tips = new Map();
        this._tip = new St.Label({style_class: 'inktex-tooltip', visible: false});
        Main.uiGroup.add_child(this._tip);
        this._tipId = 0;
        for (const button of [this._correct, this._pin, this._large, ...tools.get_children()]) {
            if (button instanceof St.Button && button.name)
                this._addTooltip(button);
        }

        this.actor.add_child(this._grip);
        this.actor.add_child(this._canvas);
        this.actor.add_child(this._candidates);
        this.actor.add_child(this._editor);
        this.actor.add_child(tools);
        // Above the windows; chrome takes the pointer where it is.
        Main.layoutManager.addTopChrome(this.actor);
    }

    _tool(icon, action, name = '') {
        const button = new St.Button({
            name,
            style_class: 'button',
            can_focus: false,
            child: new St.Icon({icon_name: icon, icon_size: 16}),
        });
        button.connect('clicked', action);
        return button;
    }

    /** Shows the button's tooltip once the pointer rests on it. */
    _addTooltip(button) {
        if (button._inktexTip)
            return;
        button._inktexTip = true;
        button.track_hover = true;
        button.connect('notify::hover', () => {
            this._hideTooltip();
            if (button.hover) {
                this._tipId = GLib.timeout_add(GLib.PRIORITY_DEFAULT, TOOLTIP_DELAY_MS, () => {
                    this._tipId = 0;
                    this._showTooltip(button);
                    return GLib.SOURCE_REMOVE;
                });
            }
        });
        button.connect('clicked', () => this._hideTooltip());
    }

    _showTooltip(button) {
        const text = this._tips.get(button.name);
        if (!text || !this.actor.visible)
            return;
        this._tip.text = text;
        this._tip.show();
        const [x, y] = button.get_transformed_position();
        const [w, h] = button.get_transformed_size();
        const [, tipH] = this._tip.get_preferred_height(-1);
        const [, tipW] = this._tip.get_preferred_width(-1);
        // Under the button, or above it at the bottom of the screen; never
        // past the screen's sides.
        const below = y + h + 6;
        const top = below + tipH <= global.stage.height ? below : y - tipH - 6;
        const left = Math.max(0, Math.min(x + w / 2 - tipW / 2, global.stage.width - tipW));
        this._tip.set_position(Math.round(left), Math.round(top));
        debug(`tooltip ${button.name}: ${text}`);
    }

    _hideTooltip() {
        if (this._tipId) {
            GLib.source_remove(this._tipId);
            this._tipId = 0;
        }
        this._tip?.hide();
    }

    destroy() {
        this.hide();
        this._tip.destroy();
        global.display.disconnect(this._acceleratorId);
        this._keyboard = null;
        this.actor.destroy();
    }

    /**
     * Holds the keys inktex-pad says to (Keys: the undo shortcut while
     * there is ink to undo, the keys that pick candidates, Escape), only
     * while the pad is shown and no candidate is being corrected.
     */
    _syncKeys() {
        const wanted = this.actor.visible && !this._editing ? this._keys : [];
        const held = [...this._held.values()];
        if (JSON.stringify(wanted) === JSON.stringify(held))
            return;
        for (const [id, [accelerator]] of this._held) {
            const name = Meta.external_binding_name_for_action(id);
            global.display.ungrab_accelerator(id);
            Main.wm.allowKeybinding(name, Shell.ActionMode.NONE);
            debug(`key ${accelerator} released`);
        }
        this._held.clear();
        for (const [accelerator, action] of wanted) {
            const id = global.display.grab_accelerator(accelerator, Meta.KeyBindingFlags.NONE);
            if (id === Meta.KeyBindingAction.NONE) {
                debug(`cannot hold the key ${accelerator}`);
                continue;
            }
            Main.wm.allowKeybinding(Meta.external_binding_name_for_action(id),
                Shell.ActionMode.ALL);
            this._held.set(id, [accelerator, action]);
            debug(`key ${accelerator} held: ${action}`);
        }
    }

    /** A held key was pressed: `action` is inktex-pad's name for it. */
    _keyPressed(accelerator, action) {
        debug(`${action} by key ${accelerator}`);
        const choose = /^choose (\d+)$/.exec(action);
        const image = /^(copy )?image (\d+)$/.exec(action);
        if (action === 'undo')
            callInk('Undo').catch(e => this._failed(e));
        else if (action === 'clear')
            callInk('Clear').catch(e => this._failed(e));
        else if (action === 'close')
            this.hide();
        else if (choose)
            this._choose(Number(choose[1]));
        else if (image)
            this._pickImage(Number(image[2]), Boolean(image[1]));
    }

    /** How a click picks a candidate with these modifiers held. */
    _pickMode(mods) {
        if (!this._images || !(mods & Clutter.ModifierType.SHIFT_MASK))
            return '';
        return mods & Clutter.ModifierType.CONTROL_MASK ? 'copy image' : 'image';
    }

    /**
     * Follows Shift and Control while candidates are shown and images can
     * be made: the shell sees no key events meant for the application, so
     * it looks at the keyboard's state now and then.
     */
    _syncModifierPoll() {
        const wanted = this.actor.visible && this._images &&
            (this._candidateList?.length ?? 0) > 0;
        if (wanted && !this._modifierPoll) {
            this._modifierPoll = GLib.timeout_add(GLib.PRIORITY_DEFAULT, MODIFIER_POLL_MS,
                () => {
                    this._setPick(this._pickMode(global.get_pointer()[2]));
                    return GLib.SOURCE_CONTINUE;
                });
        } else if (!wanted && this._modifierPoll) {
            GLib.source_remove(this._modifierPoll);
            this._modifierPoll = 0;
            this._setPick('');
        }
    }

    _setPick(pick) {
        if (pick === this._pick)
            return;
        this._pick = pick;
        debug(`pick mode ${pick || 'text'}`);
        // Only the badges change: buttons replaced under the pointer would
        // lose a click.
        for (const button of this._candidates.get_children()) {
            const badge = findNamed(button, 'pick');
            if (badge)
                showPick(badge, pick);
        }
    }

    /** The key that inserts candidate `index`, if one does. */
    _keyFor(index) {
        const key = this._keys.find(([k, a]) => a === `choose ${index}` && k.length === 1);
        return key ? key[0] : null;
    }

    show() {
        // Opened again while fading out: it stays.
        this._fade = null;
        this.actor.remove_all_transitions();
        this.actor.opacity = 255;
        if (this.actor.visible) {
            debug('already shown');
            return;
        }
        this._signal = Gio.DBus.session.signal_subscribe(INK_NAME, INK_IFACE, 'Changed',
            INK_PATH, null, Gio.DBusSignalFlags.NONE,
            (_c, _s, _p, _i, _n, params) => this._update(params.deepUnpack()));
        this._penNoticeSignal = Gio.DBus.session.signal_subscribe(INK_NAME, INK_IFACE,
            'PenNotice', INK_PATH, null, Gio.DBusSignalFlags.NONE,
            (_c, _s, _p, _i, _n, params) => this._setPenNotice(params.deepUnpack()[0]));
        this._penSignal = Gio.DBus.session.signal_subscribe(INK_NAME, INK_IFACE, 'Pen',
            INK_PATH, null, Gio.DBusSignalFlags.NONE,
            (_c, _s, _p, _i, _n, params) => this._pen(params.deepUnpack()));
        this._keysSignal = Gio.DBus.session.signal_subscribe(INK_NAME, INK_IFACE, 'Keys',
            INK_PATH, null, Gio.DBusSignalFlags.NONE,
            (_c, _s, _p, _i, _n, params) => this._setKeys(params.deepUnpack()[0]));
        this._viewSignal = Gio.DBus.session.signal_subscribe(INK_NAME, INK_IFACE, 'View',
            INK_PATH, null, Gio.DBusSignalFlags.NONE,
            (_c, _s, _p, _i, _n, params) => this._setView(params.deepUnpack()));
        // The captured pen pans with the pan key too: inktex-pad is told
        // what is held.
        const keymap = global.stage.context.get_backend().get_default_seat().get_keymap();
        this._keymapSignal = keymap.connect('state-changed',
            () => tellInk('SetHeld', new GLib.Variant('(u)', [heldBits(keymap.get_modifier_state())])));
        this.actor.show();
        // Full-screen windows go straight to the display, above the shell,
        // unless composited.
        global.compositor.disable_unredirect();
        this._place();
        callInk('GetButtonErases', null, '(b)')
            .then(reply => {
                [this._buttonErases] = reply.deepUnpack();
            })
            .catch(e => debug(`no eraser setting: ${e.message}`));
        callInk('GetView', null, '(dds)')
            .then(reply => {
                const [x, y, panKey] = reply.deepUnpack();
                this._view = [x, y];
                this._panKey = panKey;
                this._canvas.queue_repaint();
            })
            .catch(e => debug(`no view: ${e.message}`));
        callInk('GetKeys', null, '(a(ss))')
            .then(reply => this._setKeys(reply.deepUnpack()[0]))
            .catch(e => debug(`no keys: ${e.message}`));
        callInk('GetImages', null, '(b)')
            .then(reply => {
                [this._images] = reply.deepUnpack();
                this._syncModifierPoll();
            })
            .catch(e => debug(`no images: ${e.message}`));
        callInk('GetTooltips', null, '(a(ss))')
            .then(reply => {
                this._tips = new Map(reply.deepUnpack()[0]);
            })
            .catch(e => debug(`no tooltips: ${e.message}`));
        callInk('GetPenNotice', null, '(s)')
            .then(reply => this._setPenNotice(reply.deepUnpack()[0]))
            .catch(e => debug(`no pen notice: ${e.message}`));
        callInk('GetLarge', null, '(b)')
            .then(reply => {
                [this._large.checked] = reply.deepUnpack();
            })
            .catch(e => debug(`no large pad: ${e.message}`));
        callInk('GetPinned', null, '(b)')
            .then(reply => {
                [this._pin.checked] = reply.deepUnpack();
            })
            .catch(e => debug(`no pin: ${e.message}`));
        callInk('GetState', null, '(ssasaa(dd))')
            .then(state => this._update(state.deepUnpack()))
            .catch(e => this._failed(e));
        debug('shown');
    }

    hide() {
        if (!this.actor.visible)
            return;
        this._hideTooltip();
        this._endDrag();
        this._finishCorrecting(false);
        this._fade = null;
        this.actor.remove_all_transitions();
        this.actor.hide();
        this._syncKeys();
        this._syncModifierPoll();
        global.compositor.enable_unredirect();
        if (this._signal) {
            Gio.DBus.session.signal_unsubscribe(this._signal);
            this._signal = 0;
            Gio.DBus.session.signal_unsubscribe(this._keysSignal);
            this._keysSignal = 0;
            Gio.DBus.session.signal_unsubscribe(this._penSignal);
            this._penSignal = 0;
            Gio.DBus.session.signal_unsubscribe(this._penNoticeSignal);
            this._penNoticeSignal = 0;
            Gio.DBus.session.signal_unsubscribe(this._viewSignal);
            this._viewSignal = 0;
            global.stage.context.get_backend().get_default_seat().get_keymap()
                .disconnect(this._keymapSignal);
            this._keymapSignal = 0;
            this._view = [0, 0];
            this._leaning = {edge: '', glow: 0, sliding: false};
            this._panning = false;
            this._penNotice = '';
            this._penAt = null;
            this._penStroke = null;
            this._canvasSent = null;
        }
        // The ink goes with the pad: the next one starts empty. With no
        // callback, the call asks for no answer.
        Gio.DBus.session.call(INK_NAME, INK_PATH, INK_IFACE, 'Close', null, null,
            Gio.DBusCallFlags.NO_AUTO_START, -1, null, null);
        this._current = null;
        debug('hidden');
    }

    /** The monitor's size, and the pad's size beyond its canvas. */
    _measure() {
        const monitor = Main.layoutManager.primaryMonitor;
        if (!monitor)
            return null;
        const [, width] = this.actor.get_preferred_width(-1);
        const [, height] = this.actor.get_preferred_height(width);
        const chrome = [Math.ceil(width - this._canvas.width),
            Math.ceil(height - this._canvas.height)];
        return {monitor, area: [monitor.width, monitor.height], chrome};
    }

    /** Where the pad was left (or bottom centre), above the windows. */
    _place() {
        const m = this._measure();
        if (!m)
            return;
        if (this._placement) {
            this._apply(this._placement);
            return;
        }
        // Bottom centre at once; then where it was left, once known.
        const [, width] = this.actor.get_preferred_width(-1);
        const [, height] = this.actor.get_preferred_height(width);
        this.actor.set_position(
            Math.floor(m.monitor.x + (m.monitor.width - width) / 2),
            Math.floor(m.monitor.y + m.monitor.height - height));
        callInk('Place', new GLib.Variant('((ii)(ii))', [m.area, m.chrome]), '(iiii)')
            .then(reply => this._apply(reply.deepUnpack()))
            .catch(e => debug(`no placement: ${e.message}`));
    }

    /**
     * The large pad on or off: inktex-pad remembers it, and placing the
     * pad again gives the large placement or the one the user left.
     */
    async _setLarge(large) {
        try {
            await callInk('SetLarge', new GLib.Variant('(b)', [large]));
            debug(`large ${large}`);
            this._placement = null;
            const m = this._measure();
            if (!m)
                return;
            const reply = await callInk('Place',
                new GLib.Variant('((ii)(ii))', [m.area, m.chrome]), '(iiii)');
            this._apply(reply.deepUnpack());
        } catch (e) {
            this._failed(e);
        }
    }

    _apply(placement) {
        const m = this._measure();
        if (!m || !this.actor.visible)
            return;
        this._placement = placement;
        const [left, top, width, height] = placement;
        this._canvas.set_size(width, height);
        // The candidates take the canvas's width, never more.
        this._candidates.width = width;
        this._candidates.clip_to_allocation = true;
        this.actor.set_position(m.monitor.x + left, m.monitor.y + top);
        // The captured pen maps the tablet onto the canvas: its size.
        if (width !== this._canvasSent?.[0] || height !== this._canvasSent?.[1]) {
            this._canvasSent = [width, height];
            callInk('SetCanvas', new GLib.Variant('(ii)', [width, height]))
                .catch(e => debug(`no canvas size sent: ${e.message}`));
        }
        this._reportSoon();
    }

    _reportSoon() {
        if (!DEBUG)
            return;
        if (this._reportId)
            GLib.source_remove(this._reportId);
        this._reportId = GLib.timeout_add(GLib.PRIORITY_DEFAULT, 100, () => {
            this._reportId = 0;
            return this._reportGeometry();
        });
    }

    // Moving and resizing. Over an application window the pointer's events
    // go to the application, so while the button is down a transparent
    // shield covers the screen: every motion and the release reach the
    // shell. It is chrome, like the pad, so the application keeps the
    // keyboard (a grab would take it, ending what is being typed). Each
    // motion asks inktex-pad for the placement it makes.

    _startDrag(kind, event) {
        if (!this._placement || this._drag)
            return Clutter.EVENT_PROPAGATE;
        const [x, y] = event.get_coords();
        const m = this._measure();
        this._drag = {
            kind, x, y, m,
            from: this._placement,
            pending: Promise.resolve(),
            shield: new St.Widget({
                reactive: true,
                x: 0, y: 0, width: global.stage.width, height: global.stage.height,
            }),
            watch: global.stage.connect('captured-event', (_s, e) => this._dragEvent(e)),
        };
        Main.layoutManager.addTopChrome(this._drag.shield);
        return Clutter.EVENT_STOP;
    }

    _dragEvent(event) {
        const drag = this._drag;
        let type = event.type();
        if (type !== Clutter.EventType.MOTION && type !== Clutter.EventType.BUTTON_RELEASE)
            return Clutter.EVENT_PROPAGATE;
        // A release the shell missed (before the shield was in place): the
        // first motion without a button ends the drag.
        if (type === Clutter.EventType.MOTION && !(event.get_state() & BUTTONS))
            type = Clutter.EventType.BUTTON_RELEASE;
        const [x, y] = event.get_coords();
        const delta = [Math.round(x - drag.x), Math.round(y - drag.y)];
        const args = new GLib.Variant('(s(iiii)(ii)(ii)(ii))',
            [drag.kind, drag.from, delta, drag.m.area, drag.m.chrome]);
        drag.pending = drag.pending
            .then(() => callInk('Adjust', args, '(iiii)'))
            .then(reply => this._apply(reply.deepUnpack()))
            .catch(e => debug(`cannot ${drag.kind}: ${e.message}`));
        if (type === Clutter.EventType.BUTTON_RELEASE) {
            drag.pending.then(() => callInk('Remember',
                new GLib.Variant('(iiii)', this._placement)))
                .catch(e => debug(`not remembered: ${e.message}`));
            this._endDrag();
        }
        return Clutter.EVENT_STOP;
    }

    _endDrag() {
        if (this._drag) {
            global.stage.disconnect(this._drag.watch);
            this._drag.shield.destroy();
            this._drag = null;
        }
    }

    /** For tests: where the canvas and candidates are on the screen. */
    _reportGeometry() {
        if (!this.actor.visible)
            return GLib.SOURCE_REMOVE;
        const actors = [['canvas', this._canvas], ['grip', this._grip], ['pin', this._pin],
            ['large', this._large], ['clear', this._clear],
            ['resize', this._resize], ...this._candidates.get_children().map(b => [b.name, b])];
        for (const [name, actor] of actors) {
            const [x, y] = actor.get_transformed_position();
            const [w, h] = actor.get_transformed_size();
            debug(`geometry ${name} ${Math.round(x)} ${Math.round(y)} ${Math.round(w)} ${Math.round(h)}`);
        }
        return GLib.SOURCE_REMOVE;
    }

    /**
     * The captured pen (inktex-pad reads the tablet itself, the
     * pen_capture setting): where it is on the canvas, and the stroke it
     * is drawing, which inktex-pad adds to the ink when it ends.
     */
    _pen([kind, [x, y], erasing]) {
        if (kind === 'down' || kind === 'up')
            debug(`pen ${kind} ${Math.round(x)} ${Math.round(y)}`);
        if (kind === 'leave') {
            this._penAt = null;
        } else {
            this._penAt = [x, y];
            // Hovering, whether touching would erase: the ring shows it.
            if (kind === 'hover' && erasing !== this._hoverErasing)
                debug(`pen hovers as ${erasing ? 'an eraser' : 'ink'}`);
            if (kind === 'hover')
                this._hoverErasing = erasing;
            if (kind === 'down') {
                this._penStroke = [[x, y]];
                this._penErasing = erasing;
            } else if (kind === 'move') {
                this._penStroke?.push([x, y]);
            } else if (kind === 'up') {
                this._penStroke = null;
            }
        }
        this._canvas.queue_repaint();
    }

    _statusText(status, message) {
        if (status === 'failed')
            return `Not recognized: ${message}`;
        // While empty: why the pen is not captured, if capture is on.
        if (status === 'empty' && this._penNotice)
            return this._penNotice;
        return STATUS_TEXT[status] ?? status;
    }

    /** Why the pen is not captured (inktex-pad), or empty. */
    _setPenNotice(notice) {
        this._penNotice = notice;
        if (notice)
            debug(`pen notice: ${notice}`);
        if (!this._editing && this._lastStatus === 'empty')
            this._status.text = this._statusText('empty', '');
    }

    /** The keys to hold changed; the candidates' labels show them. */
    _setKeys(keys) {
        const labels = this._candidateList?.map((_l, i) => this._keyFor(i));
        this._keys = keys;
        this._syncKeys();
        const now = this._candidateList?.map((_l, i) => this._keyFor(i));
        if (JSON.stringify(labels) !== JSON.stringify(now))
            this._showCandidates(null, this._candidateList, ++this._shown);
    }

    _update([status, message, candidates, strokes]) {
        this._strokes = strokes;
        this._canvas.queue_repaint();
        if (!this._editing) {
            this._lastStatus = status;
            this._status.text = this._statusText(status, message);
        }
        // Candidates are shown once their previews are known: a button
        // whose label changed under the pointer would lose the click.
        this._shown++;
        this._showCandidates(status, candidates, this._shown);
    }

    /** Shows the candidates; `status` null: only their keys changed. */
    async _showCandidates(status, candidates, shown) {
        let previews = candidates;
        if (candidates.length > 0) {
            try {
                const reply = await callInk('Preview',
                    new GLib.Variant('(as)', [candidates]), '(as)');
                [previews] = reply.deepUnpack();
                debug(`previews ${JSON.stringify(previews)}`);
            } catch (e) {
                debug(`no previews: ${e.message}`);
            }
        }
        if (shown !== this._shown)
            return; // newer candidates came meanwhile
        // New candidates under the one being corrected: the correction is
        // of something no longer there.
        if (this._editing && candidates[this._editing.index] !== this._editing.latex)
            this._finishCorrecting(false);
        this._candidateList = candidates;
        this._correct.reactive = candidates.length > 0;
        this._candidates.destroy_all_children();
        candidates.forEach((latex, i) => {
            const button = new St.Button({
                style_class: 'button',
                name: `candidate${i}`,
                can_focus: false,
                // A side button (a pen's, or the right mouse button)
                // corrects the candidate instead of inserting it.
                button_mask: St.ButtonMask.ONE | St.ButtonMask.TWO | St.ButtonMask.THREE,
                child: candidateLabel(previews[i] ?? latex, latex, this._keyFor(i), this._pick),
            });
            button.connect('clicked', (_b, clicked) => {
                const pick = this._pickMode(global.get_pointer()[2]);
                if (clicked !== Clutter.BUTTON_PRIMARY)
                    this._startCorrecting(i);
                else if (pick)
                    this._pickImage(i, pick === 'copy image');
                else
                    this._choose(i);
            });
            this._candidates.add_child(button);
        });
        // An invisible two-line candidate keeps the row's height whatever
        // it holds, so the pad never changes size and the canvas stays put.
        this._candidates.add_child(new St.Button({
            style_class: 'button',
            name: 'placeholder',
            opacity: 0,
            reactive: false,
            can_focus: false,
            child: candidateLabel('½', '\\frac{1}{2}'),
        }));
        if (status !== null)
            debug(`status ${status} candidates ${JSON.stringify(candidates)}`);
        debug(`keys ${JSON.stringify(candidates.map((_l, i) => this._keyFor(i)).filter(k => k))}`);
        this._syncModifierPoll();
        this._reportSoon();
    }

    /**
     * Opens candidate `index` for correction: its LaTeX in a field that has
     * the keyboard (the pad is modal) until Enter inserts it or Escape
     * gives up.
     */
    _startCorrecting(index) {
        const latex = this._candidateList?.[index];
        if (latex === undefined)
            return;
        this._editing = {index, latex};
        this._editor.text = latex;
        this._candidates.hide();
        this._editor.show();
        this._status.text = 'Correct the LaTeX, then press Enter (Escape cancels)';
        this._syncKeys();
        this._grab ??= Main.pushModal(this.actor);
        this._editor.clutter_text.grab_key_focus();
        debug(`correcting ${index} ${JSON.stringify(latex)}`);
    }

    /** Closes the field, giving the keyboard back; Enter inserts. */
    _finishCorrecting(accept) {
        const editing = this._editing;
        if (!editing)
            return;
        const text = this._editor.text;
        this._editing = null;
        this._editor.hide();
        this._candidates.show();
        if (this._grab) {
            Main.popModal(this._grab);
            this._grab = null;
        }
        this._syncKeys();
        debug('correcting done');
        if (accept)
            this._choose(editing.index, text);
        else
            this._status.text = STATUS_TEXT.ready;
    }

    async _choose(index, corrected = null) {
        try {
            const reply = corrected === null
                ? await callInk('Pick', new GLib.Variant('(u)', [index]), '(sbb)')
                : await callInk('PickCorrected',
                    new GLib.Variant('(us)', [index, corrected]), '(sbb)');
            const [text, committed, closes] = reply.deepUnpack();
            if (!text)
                return;
            if (committed) {
                this._inserted(closes);
                return;
            }
            // Not taken by the engine: insert it through the shell, once
            // the text field has the keyboard back (after a correction it
            // takes a moment).
            if (corrected !== null)
                await textFieldFocused(1000);
            if (Main.inputMethod.currentFocus) {
                Main.inputMethod.commit(text);
                debug(`inserted ${text} through the shell`);
                this._inserted(closes);
                return;
            }
            St.Clipboard.get_default().set_text(St.ClipboardType.CLIPBOARD, text);
            this._status.text = `Copied ${text} to the clipboard: no text field took it`;
        } catch (e) {
            this._failed(e);
        }
    }

    /**
     * Candidate `index` as an image: inktex-pad draws it; the PNG goes on
     * the clipboard and, unless `copyOnly` or the settings say not to, is
     * pasted with Ctrl+V.
     */
    async _pickImage(index, copyOnly) {
        this._status.text = 'Drawing the formula…';
        try {
            const reply = await callInk('PickImage',
                new GLib.Variant('(ub)', [index, copyOnly]), '(sayaybbs)');
            const [latex, png, _svg, paste, closes, error] = reply.deepUnpack();
            if (error || png.length === 0) {
                this._status.text = `Not drawn: ${error}`;
                debug(`image not drawn: ${error}`);
                return;
            }
            St.Clipboard.get_default().set_content(St.ClipboardType.CLIPBOARD,
                'image/png', new GLib.Bytes(png));
            debug(`copied image of ${JSON.stringify(latex)}: ${png.length} bytes`);
            // Into the focused window, text field or not (an image editor).
            const pasted = paste && this._paste();
            this._inserted(closes);
            this._status.text = pasted
                ? 'Pasted as an image'
                : 'Copied as an image: paste it with Ctrl+V';
        } catch (e) {
            this._failed(e);
        }
    }

    /** Ctrl+V from a virtual keyboard, as the on-screen keyboard types. */
    _paste() {
        const seat = global.stage.context.get_backend().get_default_seat();
        this._keyboard ??= seat.create_virtual_device(Clutter.InputDeviceType.KEYBOARD_DEVICE);
        const time = GLib.get_monotonic_time();
        const {PRESSED, RELEASED} = Clutter.KeyState;
        this._keyboard.notify_keyval(time, Clutter.KEY_Control_L, PRESSED);
        this._keyboard.notify_keyval(time, Clutter.KEY_v, PRESSED);
        this._keyboard.notify_keyval(time, Clutter.KEY_v, RELEASED);
        this._keyboard.notify_keyval(time, Clutter.KEY_Control_L, RELEASED);
        debug('pasted');
        return true;
    }

    /** The canvas glows and fades back; the pad fades out unless pinned. */
    _inserted(closes) {
        this._glow = GLib.get_monotonic_time();
        this._status.text = 'Inserted';
        debug(`inserted, ${closes ? 'closing' : 'staying open'}`);
        const glow = () => {
            this._canvas.queue_repaint();
            return this._glowLeft() > 0 ? GLib.SOURCE_CONTINUE : GLib.SOURCE_REMOVE;
        };
        GLib.timeout_add(GLib.PRIORITY_DEFAULT, 16, glow);
        if (closes) {
            // Only this fade, if not cancelled, hides the pad.
            const fade = {};
            this._fade = fade;
            this.actor.ease({
                opacity: 0,
                duration: FADE_MS,
                mode: Clutter.AnimationMode.EASE_OUT_QUAD,
                onStopped: finished => {
                    if (finished && this._fade === fade)
                        this.hide();
                },
            });
        }
    }

    /** How much of the glow is left, from 1 to 0. */
    _glowLeft() {
        if (!this._glow)
            return 0;
        return Math.max(0, 1 - (GLib.get_monotonic_time() - this._glow) / 1000 / GLOW_MS);
    }

    _failed(error) {
        this._status.text = `InkTeX is not available: ${error.message}`;
        debug(`error ${error.message}`);
    }

    // Drawing. Times count from the pad's first point, as in the window.

    /** Where an event is on the canvas. */
    _canvasPoint(event) {
        const [sx, sy] = event.get_coords();
        const [, x, y] = this._canvas.transform_stage_point(sx, sy);
        return [x, y];
    }

    /** An event's point in the document (the view's corner added). */
    _point(event) {
        const [x, y] = this._canvasPoint(event);
        const time = event.get_time();
        this._t0 ??= time;
        return [x + this._view[0], y + this._view[1], time - this._t0, this._pressure(event)];
    }

    /** Tells inktex-pad where the pointer is: it leans on edges. */
    _tellPointer(kind, event) {
        const [x, y] = event ? this._canvasPoint(event) : [0, 0];
        // Only near the edges, where a lean can be (inktex-pad decides
        // what is one), and once more on leaving them: not a call for
        // every motion across the canvas.
        const width = this._canvas.width;
        const near = x < EDGE_REPORT * width || x > (1 - EDGE_REPORT) * width;
        if (event && !near && !this._nearEdge)
            return;
        this._nearEdge = event !== null && near;
        tellInk('Pointer', new GLib.Variant('(sdd)', [kind, x, y]));
    }

    /** The view, as inktex-pad says: [x, y, edge, glow, sliding]. */
    _setView([x, y, edge, glow, sliding]) {
        this._view = [x, y];
        if (sliding && this._current)
            this._leanedStroke = true;
        if (edge !== this._leaning.edge || sliding !== this._leaning.sliding)
            debug(`view ${Math.round(x)} ${Math.round(y)} ${edge || 'no'} lean${sliding ? ', sliding' : ''}`);
        this._leaning = {edge, glow, sliding};
        this._canvas.queue_repaint();
    }

    _leave() {
        if (!this._current && !this._panning)
            this._tellPointer('leave', null);
        return Clutter.EVENT_PROPAGATE;
    }

    /** A pen's pressure (0 to 1); a mouse or a finger reports none. */
    _pressure(event) {
        if (!event.get_device_tool())
            return NO_PRESSURE;
        // Indexed by Clutter.InputAxis; some bindings add the count.
        let axes = event.get_axes();
        if (Array.isArray(axes) && Array.isArray(axes[0]))
            axes = axes[0];
        const pressure = Array.isArray(axes) ? axes[Clutter.InputAxis.PRESSURE] : undefined;
        return Number.isFinite(pressure) ? pressure : NO_PRESSURE;
    }

    _begin(event) {
        this._current = [this._point(event)];
        this._leanedStroke = false;
        this._tellPointer('pressed', event);
        this._canvas.queue_repaint();
        return Clutter.EVENT_STOP;
    }

    _extend(event) {
        if (this._current) {
            this._tellPointer('pressed', event);
            if (!this._leanedStroke)
                this._current.push(this._point(event));
            this._canvas.queue_repaint();
        }
        return Clutter.EVENT_STOP;
    }

    _finish() {
        const stroke = this._current;
        this._current = null;
        // Before the stroke: inktex-pad then knows whether it only leaned.
        if (stroke)
            this._tellPointer('lift', null);
        const eraser = this._eraser;
        this._eraser = null;
        if (stroke && typeof eraser === 'boolean') {
            debug(`eraser stroke ${stroke.length} points`);
            callInk('EraseStroke', new GLib.Variant('(a(dddd)b)', [stroke, eraser]))
                .catch(e => this._failed(e));
        } else if (stroke) {
            debug(`stroke ${stroke.length} points`);
            callInk('AddStroke', new GLib.Variant('(a(dddd))', [stroke]))
                .catch(e => this._failed(e));
        }
        return Clutter.EVENT_STOP;
    }

    _press(event) {
        const eraser = this._erases(event);
        if (event.get_button() !== Clutter.BUTTON_PRIMARY && eraser === null)
            return Clutter.EVENT_PROPAGATE;
        if (panKeyHeld(this._panKey, event.get_state())) {
            this._panning = true;
            const [x, y] = this._canvasPoint(event);
            tellInk('Pan', new GLib.Variant('(sdd)', ['start', x, y]));
            return Clutter.EVENT_STOP;
        }
        this._eraser = eraser;
        return this._begin(event);
    }

    /**
     * Whether a press starts an eraser path: true for a pen's eraser end,
     * false for a side button (a pen's held as it touches, or a mouse's
     * right or middle button), null for ink.
     */
    _erases(event) {
        const tool = event.get_device_tool();
        if (tool && tool.get_tool_type() === Clutter.InputDeviceToolType.ERASER)
            return true;
        const held = Clutter.ModifierType.BUTTON2_MASK | Clutter.ModifierType.BUTTON3_MASK;
        const button = event.get_button();
        if (button === Clutter.BUTTON_MIDDLE || button === Clutter.BUTTON_SECONDARY ||
            event.get_state() & held)
            return false;
        return null;
    }

    _motion(event) {
        if (this._panning) {
            const [x, y] = this._canvasPoint(event);
            tellInk('Pan', new GLib.Variant('(sdd)', ['move', x, y]));
            return Clutter.EVENT_STOP;
        }
        if (!this._current) {
            // A pen hovering leans on an edge; a mouse pointer does not.
            const tool = event.get_device_tool();
            const pen = tool && tool.get_tool_type() !== Clutter.InputDeviceToolType.MOUSE;
            this._tellPointer(pen ? 'hover' : 'pointer', event);
            return Clutter.EVENT_PROPAGATE;
        }
        return this._extend(event);
    }

    _release(event) {
        if (this._panning) {
            this._panning = false;
            const [x, y] = this._canvasPoint(event);
            tellInk('Pan', new GLib.Variant('(sdd)', ['end', x, y]));
            return Clutter.EVENT_STOP;
        }
        if (this._current && !this._leanedStroke)
            this._current.push(this._point(event));
        return this._finish();
    }

    _touch(event) {
        switch (event.type()) {
        case Clutter.EventType.TOUCH_BEGIN:
            this._eraser = null;
            return this._begin(event);
        case Clutter.EventType.TOUCH_UPDATE:
            return this._extend(event);
        case Clutter.EventType.TOUCH_END:
            return this._finish();
        case Clutter.EventType.TOUCH_CANCEL:
            if (this._current)
                this._tellPointer('lift', null);
            this._current = null;
            this._canvas.queue_repaint();
            return Clutter.EVENT_STOP;
        default:
            return Clutter.EVENT_PROPAGATE;
        }
    }

    /**
     * A faint shade at each edge the ink goes on past, and the glow of a
     * lean on an edge: it builds up, and is strongest while the view
     * slides.
     */
    _drawEdges(cr, width, height) {
        const [vx] = this._view;
        let x0 = Infinity, x1 = -Infinity;
        for (const points of this._strokes) {
            for (const [x] of points) {
                x0 = Math.min(x0, x);
                x1 = Math.max(x1, x);
            }
        }
        const shade = (from, to) => {
            const g = new Cairo.LinearGradient(from, 0, to, 0);
            g.addColorStopRGBA(0, 0, 0, 0, 0.12);
            g.addColorStopRGBA(1, 0, 0, 0, 0);
            cr.setSource(g);
            cr.rectangle(Math.min(from, to), 0, Math.abs(to - from), height);
            cr.fill();
        };
        if (x0 < vx)
            shade(0, 16);
        if (x1 > vx + width)
            shade(width, width - 16);
        const {edge, glow, sliding} = this._leaning;
        if (!edge)
            return;
        const band = 1.5 * Math.max(width * 0.06, 24);
        const alpha = sliding ? 0.4 : 0.08 + 0.22 * glow;
        const [from, to] = edge === 'left' ? [0, band] : [width, width - band];
        const g = new Cairo.LinearGradient(from, 0, to, 0);
        g.addColorStopRGBA(0, 0.2, 0.45, 0.95, alpha);
        g.addColorStopRGBA(1, 0.2, 0.45, 0.95, 0);
        cr.setSource(g);
        cr.rectangle(Math.min(from, to), 0, band, height);
        cr.fill();
    }

    _draw(area) {
        const cr = area.get_context();
        const [width, height] = area.get_surface_size();
        cr.setSourceRGB(1, 1, 1);
        cr.rectangle(0, 0, width, height);
        cr.fill();
        const glow = this._glowLeft();
        if (glow > 0) {
            cr.setSourceRGBA(0.2, 0.7, 0.35, 0.22 * glow);
            cr.rectangle(0, 0, width, height);
            cr.fill();
        }
        this._drawEdges(cr, width, height);
        cr.save();
        cr.translate(-this._view[0], -this._view[1]);
        cr.setSourceRGB(0, 0, 0);
        cr.setLineWidth(3);
        cr.setLineCap(1); // round
        cr.setLineJoin(1); // round
        for (const points of this._strokes)
            polyline(cr, points);
        if (this._current) {
            if (this._eraser === true || (this._eraser === false && this._buttonErases)) {
                // An eraser's path: wide, faint red.
                cr.setSourceRGBA(0.85, 0.25, 0.25, 0.35);
                cr.setLineWidth(2 * ERASER_RADIUS);
            }
            polyline(cr, this._current);
        }
        cr.restore();
        if (this._penStroke) {
            if (this._penErasing) {
                cr.setSourceRGBA(0.85, 0.25, 0.25, 0.35);
                cr.setLineWidth(2 * ERASER_RADIUS);
            } else {
                cr.setSourceRGB(0, 0, 0);
                cr.setLineWidth(3);
            }
            polyline(cr, this._penStroke);
        }
        if (this._penAt) {
            // The captured pen: a ring where it is, or a faint red disc,
            // the eraser's size, where touching would erase.
            if (this._hoverErasing || (this._penStroke && this._penErasing)) {
                cr.setSourceRGBA(0.85, 0.25, 0.25, 0.35);
                cr.arc(this._penAt[0], this._penAt[1], ERASER_RADIUS, 0, 2 * Math.PI);
                cr.fill();
            } else {
                cr.setSourceRGBA(0.2, 0.4, 0.9, 0.7);
                cr.setLineWidth(1.5);
                cr.arc(this._penAt[0], this._penAt[1], 5, 0, 2 * Math.PI);
                cr.stroke();
            }
        }
        cr.$dispose();
    }
}

export default class InkTeXExtension extends Extension {
    enable() {
        this._pad = new Pad();
        this._service = Gio.DBusExportedObject.wrapJSObject(SHELL_IFACE_XML, {
            Show: () => this._pad.show(),
            Hide: () => this._pad.hide(),
        });
        this._service.export(Gio.DBus.session, SHELL_PATH);
        this._name = Gio.bus_own_name_on_connection(Gio.DBus.session, SHELL_NAME,
            Gio.BusNameOwnerFlags.NONE, null, null);
        debug('enabled');
    }

    disable() {
        Gio.bus_unown_name(this._name);
        this._service.unexport();
        this._service = null;
        this._pad.destroy();
        this._pad = null;
    }
}
