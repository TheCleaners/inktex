// SPDX-License-Identifier: MIT OR Apache-2.0
#include "engine.h"

#include <algorithm>
#include <string>
#include <utility>
#include <vector>

#include <fcitx-utils/key.h>
#include <dbus_public.h>
#include <fcitx-utils/dbus/bus.h>
#include <fcitx-utils/log.h>
#include <fcitx/candidatelist.h>
#include <fcitx/event.h>
#include <fcitx/inputcontext.h>
#include <fcitx/inputcontextmanager.h>
#include <fcitx/inputpanel.h>
#include <fcitx/text.h>
#include <fcitx/userinterface.h>

namespace inktex {
namespace {

FCITX_DEFINE_LOG_CATEGORY(inktexLog, "inktex");
#define INKTEX_DEBUG() FCITX_LOGC(::inktex::inktexLog, Debug)

/// One entry of the candidate list; clicking it commits it.
class Candidate final : public fcitx::CandidateWord {
public:
    Candidate(Engine *engine, std::string label, std::size_t index)
        : fcitx::CandidateWord(fcitx::Text(std::move(label))), engine_(engine),
          index_(index) {}

    void select(fcitx::InputContext *ic) const override {
        engine_->selectOnPage(ic, index_);
    }

private:
    Engine *engine_;
    std::size_t index_;
};

std::uint32_t modifiers(fcitx::KeyStates states) {
    std::uint32_t mods = 0;
    if (states.test(fcitx::KeyState::Shift)) {
        mods |= INKTEX_MOD_SHIFT;
    }
    if (states.test(fcitx::KeyState::Ctrl)) {
        mods |= INKTEX_MOD_CONTROL;
    }
    if (states.test(fcitx::KeyState::Alt)) {
        mods |= INKTEX_MOD_ALT;
    }
    if (states.testAny(
            fcitx::KeyStates{fcitx::KeyState::Super, fcitx::KeyState::Super2})) {
        mods |= INKTEX_MOD_SUPER;
    }
    return mods;
}

} // namespace

constexpr char kBusName[] = "org.inktex.Frontend";
constexpr char kObjectPath[] = "/org/inktex/Frontend1";
constexpr char kInterface[] = "org.inktex.Frontend1";

Engine::Engine(fcitx::Instance *instance) : instance_(instance) {
    instance_->inputContextManager().registerProperty("inktexState",
                                                      &factory_);
    handlers_.emplace_back(instance_->watchEvent(
        fcitx::EventType::InputContextFocusIn,
        fcitx::EventWatcherPhase::Default, [this](fcitx::Event &event) {
            auto &focus = static_cast<fcitx::InputContextEvent &>(event);
            auto *ic = focus.inputContext();
            INKTEX_DEBUG() << "focus in " << ic->program() << " ("
                           << ic->frontendName() << "), holding "
                           << held_.size() << " bytes";
            // On Wayland a client may get a new context when refocused, and
            // a context that is gone cannot take the text: then the next
            // focused context does.
            if (!held_.empty() &&
                (ic == heldFor_.get() || !heldFor_.isValid() || heldAnyContext_)) {
                INKTEX_DEBUG() << "held text committed to " << ic->program();
                ic->commitString(std::exchange(held_, {}));
                heldFor_.unwatch();
            }
        }));
    handlers_.emplace_back(instance_->watchEvent(
        fcitx::EventType::InputContextFocusOut,
        fcitx::EventWatcherPhase::Default, [](fcitx::Event &event) {
            auto &focus = static_cast<fcitx::InputContextEvent &>(event);
            INKTEX_DEBUG() << "focus out " << focus.inputContext()->program();
        }));
    // Before any input method: the pad's shortcuts work whichever is active.
    handlers_.emplace_back(instance_->watchEvent(
        fcitx::EventType::InputContextKeyEvent,
        fcitx::EventWatcherPhase::PreInputMethod, [this](fcitx::Event &event) {
            claimedKey(static_cast<fcitx::KeyEvent &>(event));
        }));
    exportService();
}

Engine::~Engine() {
    if (auto *addon = dbus()) {
        addon->call<fcitx::IDBusModule::bus>()->releaseName(kBusName);
    }
}

void Engine::exportService() {
    // Without fcitx5's D-Bus module (no session bus) the pad cannot reach
    // the engine; typing still works.
    auto *addon = dbus();
    if (!addon) {
        FCITX_WARN() << "InkTeX: no D-Bus module; the drawing pad cannot commit";
        return;
    }
    auto *bus = addon->call<fcitx::IDBusModule::bus>();
    watcher_ = std::make_unique<fcitx::dbus::ServiceWatcher>(*bus);
    if (!bus->addObjectVTable(kObjectPath, kInterface, service_)) {
        FCITX_WARN() << "InkTeX: cannot export " << kObjectPath;
        return;
    }
    // The newest frontend takes the name; the pad talks to whichever input
    // method framework started last.
    if (!bus->requestName(kBusName,
                          fcitx::Flags<fcitx::dbus::RequestNameFlag>{
                              fcitx::dbus::RequestNameFlag::ReplaceExisting,
                              fcitx::dbus::RequestNameFlag::AllowReplacement})) {
        FCITX_WARN() << "InkTeX: cannot own " << kBusName;
    }
}

void FrontendService::commit(const std::string &text) {
    engine_->commitFromPad(text);
}

void FrontendService::claim(const std::vector<std::string> &shortcuts) {
    engine_->claim(currentMessage()->sender(), shortcuts);
}

void FrontendService::paste() { engine_->pasteFromPad(); }

void Engine::pasteFromPad() {
    auto *ic = instance_->lastFocusedInputContext();
    if (!ic || !ic->hasFocus()) {
        throw fcitx::dbus::MethodCallError(
            "org.inktex.Frontend1.Error.NoTarget",
            "no input context to paste into");
    }
    // The Wayland frontends (input-method-v1 and v2) forward keys without
    // their modifiers: Control+V would arrive as a v.
    const auto frontend = ic->frontendName();
    if (frontend.starts_with("wayland")) {
        throw fcitx::dbus::MethodCallError(
            "org.inktex.Frontend1.Error.NotSupported",
            "this input method connection cannot send Control+V");
    }
    INKTEX_DEBUG() << "pad paste to " << ic->program() << " (" << frontend << ")";
    // v with Control; its X keycode is evdev KEY_V (47) plus 8.
    const fcitx::Key key(FcitxKey_v, fcitx::KeyState::Ctrl, 47 + 8);
    ic->forwardKey(key, false);
    ic->forwardKey(key, true);
}

void Engine::claim(const std::string &owner,
                   const std::vector<std::string> &shortcuts) {
    for (const auto &s : shortcuts) {
        if (!inktex_shortcut_valid(s.c_str())) {
            throw fcitx::dbus::MethodCallError(
                "org.inktex.Frontend1.Error.InvalidShortcut",
                ("not a shortcut: " + s).c_str());
        }
    }
    INKTEX_DEBUG() << "claimed by " << owner << ": " << shortcuts.size()
                   << " shortcuts";
    if (shortcuts.empty()) {
        claims_.erase(owner);
        claimWatches_.erase(owner);
        // Without claims the pad is told nothing, and forgets what it was
        // told: the next claims start from nothing held.
        if (claims_.empty()) {
            padModifiers_ = 0;
        }
        return;
    }
    claims_[owner] = shortcuts;
    if (watcher_ && !claimWatches_.count(owner)) {
        claimWatches_[owner] = watcher_->watchService(
            owner, [this](const std::string &name, const std::string &,
                          const std::string &newOwner) {
                if (newOwner.empty()) {
                    INKTEX_DEBUG() << name << " left: its claims end";
                    claims_.erase(name);
                    // The watch itself goes once its callback returns.
                    instance_->eventDispatcher().schedule(
                        [this, name]() { claimWatches_.erase(name); });
                }
            });
    }
}

void Engine::claimedKey(fcitx::KeyEvent &event) {
    if (claims_.empty()) {
        return;
    }
    const auto key = event.rawKey();
    const auto sym = static_cast<std::uint32_t>(key.sym());
    const auto mods = modifiers(key.states());
    // Modifiers: the pad shows what a click will do, and pans with the
    // pan key. The keys still go on to the application.
    if (const auto held = inktex_held_after(sym, event.isRelease(), mods);
        held >= 0 && held != padModifiers_) {
        padModifiers_ = held;
        service_.heldChanged(static_cast<std::uint32_t>(held));
        service_.modifiersChanged((held & INKTEX_MOD_SHIFT) != 0,
                                  (held & INKTEX_MOD_CONTROL) != 0);
    }
    // X keycodes are evdev codes plus 8: digits and Enter match by
    // position, whatever Shift makes of them.
    const auto code = key.code() >= 8 ? static_cast<std::uint32_t>(key.code() - 8) : 0;
    for (const auto &[owner, shortcuts] : claims_) {
        for (const auto &s : shortcuts) {
            if (inktex_shortcut_matches_key(s.c_str(), sym, code, mods)) {
                // Press and release both: the application sees neither.
                if (!event.isRelease()) {
                    INKTEX_DEBUG() << "shortcut " << s << " for the pad";
                    service_.shortcutPressed(s);
                }
                event.filterAndAccept();
                return;
            }
        }
    }
}

void Engine::commitFromPad(const std::string &text) {
    if (text.empty()) {
        return;
    }
    if (auto *ic = instance_->lastFocusedInputContext(); ic && ic->hasFocus()) {
        INKTEX_DEBUG() << "pad commit to focused " << ic->program();
        ic->commitString(text);
        return;
    }
    // Text already held keeps its target; otherwise the context used last
    // (fcitx5's placeholder context is not one).
    auto *ic = heldFor_.get();
    if (!ic) {
        ic = instance_->mostRecentInputContext();
        if (ic && ic->frontendName() == "dummy") {
            ic = nullptr;
        }
    }
    if (!ic) {
        throw fcitx::dbus::MethodCallError(
            "org.inktex.Frontend1.Error.NoTarget",
            "no input context to commit to");
    }
    INKTEX_DEBUG() << "pad commit held for " << ic->program() << " ("
                   << ic->frontendName() << ")";
    heldFor_ = ic->watch();
    heldAnyContext_ = ic->frontendName().starts_with("wayland");
    held_ += text;
}

State *Engine::state(fcitx::InputContext *ic) {
    return ic->propertyFor(&factory_);
}

void Engine::keyEvent(const fcitx::InputMethodEntry &, fcitx::KeyEvent &event) {
    if (event.isRelease()) {
        return;
    }
    auto *ic = event.inputContext();
    // Settings changed since the last key apply from here on (between
    // compositions only).
    if (inktex_tex_reload_settings(state(ic)->tex())) {
        INKTEX_DEBUG() << "settings applied";
    }
    // The raw key: the keysym as the layout produced it, as IBus reports.
    const auto key = event.rawKey();
    const bool handled = inktex_tex_process_key(
        state(ic)->tex(), static_cast<std::uint32_t>(key.sym()),
        modifiers(key.states()));
    INKTEX_DEBUG() << "key " << key.toString() << " sym 0x" << std::hex
                   << static_cast<std::uint32_t>(key.sym()) << std::dec
                   << (handled ? " taken" : " passed");
    // Text to commit comes first, even when the key itself passes on.
    sync(ic);
    if (handled) {
        event.filterAndAccept();
    }
}

void Engine::reset(const fcitx::InputMethodEntry &,
                   fcitx::InputContextEvent &event) {
    // Abandon the composition: a client showing it as preedit commits it
    // itself on focus-out.
    auto *ic = event.inputContext();
    inktex_tex_reset(state(ic)->tex());
    sync(ic);
}

void Engine::selectOnPage(fcitx::InputContext *ic, std::size_t index) {
    inktex_tex_select_on_page(state(ic)->tex(), index);
    sync(ic);
}

void Engine::sync(fcitx::InputContext *ic) {
    InktexTex *tex = state(ic)->tex();
    const std::string commit = inktex_tex_commit(tex);
    if (!commit.empty()) {
        ic->commitString(commit);
    }

    auto &panel = ic->inputPanel();
    panel.reset();
    const std::string preedit = inktex_tex_preedit(tex);
    if (!preedit.empty()) {
        fcitx::Text text;
        text.append(preedit, fcitx::TextFormatFlag::Underline);
        text.setCursor(static_cast<int>(preedit.size()));
        if (ic->capabilityFlags().test(fcitx::CapabilityFlag::Preedit)) {
            panel.setClientPreedit(text);
        } else {
            panel.setPreedit(text);
        }
    }

    // The visible page only: paging is TeX mode's (arrow and page keys),
    // so the list and the core never disagree about what is shown.
    const std::size_t count = inktex_tex_candidate_count(tex);
    if (count > 0) {
        const std::size_t pageSize = inktex_tex_page_size(tex);
        const std::size_t start = inktex_tex_page_start(tex);
        const std::size_t end = std::min(count, start + pageSize);
        auto list = std::make_unique<fcitx::CommonCandidateList>();
        std::vector<std::string> labels;
        for (std::size_t i = 0; i < pageSize; ++i) {
            labels.push_back(std::to_string(i + 1) + ". ");
        }
        list->setLabels(labels);
        list->setPageSize(static_cast<int>(pageSize));
        for (std::size_t i = start; i < end; ++i) {
            list->append<Candidate>(this, inktex_tex_candidate_label(tex, i),
                                    i - start);
        }
        const std::ptrdiff_t cursor = inktex_tex_cursor(tex);
        if (cursor >= 0) {
            list->setGlobalCursorIndex(
                static_cast<int>(cursor - static_cast<std::ptrdiff_t>(start)));
        }
        panel.setCandidateList(std::move(list));
    }
    ic->updatePreedit();
    ic->updateUserInterface(fcitx::UserInterfaceComponent::InputPanel);
}

fcitx::AddonInstance *Factory::create(fcitx::AddonManager *manager) {
    return new Engine(manager->instance());
}

} // namespace inktex

FCITX_ADDON_FACTORY_V2_BACKWARDS(inktex, inktex::Factory)
