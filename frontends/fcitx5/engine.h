// The InkTeX input method engine for fcitx5: a thin shell around the
// core's TeX mode (through the C ABI in crates/inktex-capi).
// SPDX-License-Identifier: MIT OR Apache-2.0
#pragma once

#include <cstddef>
#include <memory>

#include <fcitx/addonfactory.h>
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

class Engine final : public fcitx::InputMethodEngineV2 {
public:
    explicit Engine(fcitx::Instance *instance);

    void keyEvent(const fcitx::InputMethodEntry &entry,
                  fcitx::KeyEvent &event) override;
    void reset(const fcitx::InputMethodEntry &entry,
               fcitx::InputContextEvent &event) override;

    /// Commits candidate `index` of the visible page (a click).
    void selectOnPage(fcitx::InputContext *ic, std::size_t index);

private:
    /// Commits pending text, then shows the preedit and candidates.
    void sync(fcitx::InputContext *ic);
    State *state(fcitx::InputContext *ic);

    fcitx::Instance *instance_;
    fcitx::FactoryFor<State> factory_{
        [](fcitx::InputContext &) { return new State; }};
};

class Factory final : public fcitx::AddonFactory {
public:
    fcitx::AddonInstance *create(fcitx::AddonManager *manager) override;
};

} // namespace inktex
