// The InkTeX input method engine for fcitx5: a thin shell around the
// core's TeX mode (through the C ABI in crates/inktex-capi).
// SPDX-License-Identifier: MIT OR Apache-2.0
#pragma once

#include <cstddef>
#include <memory>
#include <string>
#include <vector>

#include <fcitx-utils/dbus/objectvtable.h>
#include <fcitx-utils/handlertable.h>
#include <fcitx-utils/trackableobject.h>
#include <fcitx/addonfactory.h>
#include <fcitx/addoninstance.h>
#include <fcitx/addonmanager.h>
#include <fcitx/inputcontextproperty.h>
#include <fcitx/inputmethodengine.h>
#include <fcitx/instance.h>

#include "inktex.h"

namespace inktex {

struct TexDeleter {
    void operator()(InktexTex *tex) const noexcept { inktex_tex_free(tex); }
};

/// TeX-mode state of one input context.
class State final : public fcitx::InputContextProperty {
public:
    State() : tex_(inktex_tex_new()) {}
    InktexTex *tex() const { return tex_.get(); }

private:
    std::unique_ptr<InktexTex, TexDeleter> tex_;
};

class Engine;

/// org.inktex.Frontend1: what the drawing pad calls.
class FrontendService final
    : public fcitx::dbus::ObjectVTable<FrontendService> {
public:
    explicit FrontendService(Engine *engine) : engine_(engine) {}

    void commit(const std::string &text);

private:
    Engine *engine_;
    FCITX_OBJECT_VTABLE_METHOD(commit, "Commit", "s", "");
};

class Engine final : public fcitx::InputMethodEngineV2 {
public:
    explicit Engine(fcitx::Instance *instance);
    ~Engine() override;

    void keyEvent(const fcitx::InputMethodEntry &entry,
                  fcitx::KeyEvent &event) override;
    void reset(const fcitx::InputMethodEntry &entry,
               fcitx::InputContextEvent &event) override;

    /// Commits candidate `index` of the visible page (a click).
    void selectOnPage(fcitx::InputContext *ic, std::size_t index);

    /// Commits text from the pad to the focused input context. Without
    /// one, holds it for the most recently used context and commits it when
    /// that context is focused again; throws when there is none.
    void commitFromPad(const std::string &text);

private:
    /// Commits pending text, then shows the preedit and candidates.
    void sync(fcitx::InputContext *ic);
    State *state(fcitx::InputContext *ic);
    void exportService();

    fcitx::Instance *instance_;
    FCITX_ADDON_DEPENDENCY_LOADER(dbus, instance_->addonManager());
    FrontendService service_{this};
    /// Text from the pad waiting for its input context to be focused.
    std::string held_;
    fcitx::TrackableObjectReference<fcitx::InputContext> heldFor_;
    bool heldAnyContext_ = false;
    std::vector<std::unique_ptr<fcitx::HandlerTableEntry<fcitx::EventHandler>>>
        handlers_;
    fcitx::FactoryFor<State> factory_{
        [](fcitx::InputContext &) { return new State; }};
};

class Factory final : public fcitx::AddonFactory {
public:
    fcitx::AddonInstance *create(fcitx::AddonManager *manager) override;
};

} // namespace inktex
