// The extension's settings button: opens InkTeX Settings (inktex-settings),
// which holds every InkTeX setting for all desktops, rather than a second
// copy of them here. This window closes once the app has started; it stays
// open, saying why, when the app cannot be started.

import Adw from 'gi://Adw';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';

import {ExtensionPreferences} from 'resource:///org/gnome/Shell/Extensions/js/extensions/prefs.js';

const APP_ID = 'org.inktex.Settings.desktop';

/** Starts InkTeX Settings; returns an error message, or null. */
function openSettings() {
    try {
        const app = Gio.DesktopAppInfo.new(APP_ID);
        if (app) {
            app.launch([], null);
            return null;
        }
        GLib.spawn_command_line_async('inktex-settings');
        return null;
    } catch (e) {
        return e.message;
    }
}

export default class InkTeXPreferences extends ExtensionPreferences {
    fillPreferencesWindow(window) {
        const page = new Adw.PreferencesPage();
        const group = new Adw.PreferencesGroup({
            title: 'InkTeX',
            description: 'The InkTeX settings are in the InkTeX Settings app.',
        });
        const row = new Adw.ActionRow({
            title: 'Open InkTeX Settings',
            subtitle: 'TeX typing, recognition and the drawing pad',
            activatable: true,
        });
        group.add(row);
        page.add(group);
        window.add(page);

        const open = () => {
            const error = openSettings();
            if (error === null)
                return true;
            row.subtitle = `Cannot start inktex-settings: ${error}`;
            return false;
        };
        row.connect('activated', () => {
            if (open())
                window.close();
        });
        if (open()) {
            GLib.idle_add(GLib.PRIORITY_DEFAULT, () => {
                window.close();
                return GLib.SOURCE_REMOVE;
            });
        }
    }
}
