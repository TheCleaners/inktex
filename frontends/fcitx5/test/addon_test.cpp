// The InkTeX addon inside a real fcitx5 Instance, driven through fcitx5's
// test frontend: keys go in as an application's would, commits are checked
// by the frontend, and preedit and candidates are read from the panel.
//
// The Instance runs with every addon disabled except the test frontend,
// test UI, test input method and InkTeX, in a temporary HOME.
// SPDX-License-Identifier: MIT OR Apache-2.0
#include <cstdio>
#include <cstdlib>
#include <filesystem>
#include <string>

#include <fcitx-utils/eventdispatcher.h>
#include <fcitx-utils/key.h>
#include <fcitx-utils/log.h>
#include <fcitx-utils/testing.h>
#include <fcitx/addonmanager.h>
#include <fcitx/candidatelist.h>
#include <fcitx/inputcontext.h>
#include <fcitx/inputcontextmanager.h>
#include <fcitx/inputmethodgroup.h>
#include <fcitx/inputmethodmanager.h>
#include <fcitx/inputpanel.h>
#include <fcitx/instance.h>

#include "testfrontend_public.h"

using namespace fcitx;

namespace {

int failures = 0;

void check(const char *what, bool ok) {
    std::printf("%s  %s\n", ok ? "ok  " : "FAIL", what);
    if (!ok) {
        ++failures;
    }
}

void checkEq(const char *what, const std::string &got, const std::string &want) {
    check(what, got == want);
    if (got != want) {
        std::printf("      got \"%s\", want \"%s\"\n", got.c_str(), want.c_str());
    }
}

std::string preedit(InputContext *ic) {
    auto &panel = ic->inputPanel();
    auto client = panel.clientPreedit().toString();
    return client.empty() ? panel.preedit().toString() : client;
}

int candidates(InputContext *ic) {
    auto list = ic->inputPanel().candidateList();
    return list ? list->size() : 0;
}

std::string candidate(InputContext *ic, int i) {
    auto list = ic->inputPanel().candidateList();
    return list && i < list->size() ? list->candidate(i).text().toString() : "";
}

void run(Instance *instance) {
    auto *frontend = instance->addonManager().addon("testfrontend");
    check("test frontend loaded", frontend != nullptr);
    check("inktex addon loaded",
          instance->addonManager().addon("inktex", true) != nullptr);
    if (!frontend) {
        return;
    }

    auto group = instance->inputMethodManager().currentGroup();
    group.inputMethodList().clear();
    group.inputMethodList().push_back(InputMethodGroupItem("keyboard-us"));
    group.inputMethodList().push_back(InputMethodGroupItem("inktex"));
    group.setDefaultInputMethod("");
    instance->inputMethodManager().setGroup(group);

    auto uuid = frontend->call<ITestFrontend::createInputContext>("testapp");
    auto *ic = instance->inputContextManager().findByUUID(uuid);
    check("input context created", ic != nullptr);
    if (!ic) {
        return;
    }
    // Like a real application: the client shows the preedit itself.
    ic->setCapabilityFlags(CapabilityFlags{CapabilityFlag::Preedit});
    ic->focusIn();
    instance->setCurrentInputMethod(ic, "inktex", true);
    checkEq("input method selected", instance->inputMethod(ic), "inktex");

    auto key = [&](const char *name) {
        return frontend->call<ITestFrontend::sendKeyEvent>(uuid, Key(name), false);
    };
    auto type = [&](const std::string &keys) {
        for (char c : keys) {
            key(c == '\\' ? "backslash" : std::string(1, c).c_str());
        }
    };

    // Ordinary typing passes through, without touching the preedit:
    // clients may flicker or misbehave on needless preedit updates.
    int preeditUpdates = 0;
    auto watcher = instance->watchEvent(
        EventType::InputContextUpdatePreedit, EventWatcherPhase::PreInputMethod,
        [&preeditUpdates](Event &) { ++preeditUpdates; });
    check("plain letter passes through", !key("a"));
    check("plain letter passes through", !key("b"));
    check("no preedit updates for plain typing", preeditUpdates == 0);
    key("backslash");
    check("preedit updated when composing starts", preeditUpdates == 1);
    frontend->call<ITestFrontend::pushCommitExpectation>("\\");
    key("Escape");
    check("preedit updated when composing ends", preeditUpdates == 2);
    watcher.reset();

    // \alpha + space commits "α ".
    type("\\al");
    checkEq("preedit while composing", preedit(ic), "\\al");
    check("candidates shown", candidates(ic) > 0);
    type("pha");
    checkEq("first candidate", candidate(ic, 0), "α  \\alpha");
    frontend->call<ITestFrontend::pushCommitExpectation>("α ");
    check("space consumed", key("space"));
    checkEq("preedit cleared", preedit(ic), "");
    check("candidates cleared", candidates(ic) == 0);

    // Scripts: an unbraced script converts its first character at once.
    check("x passes through", !key("x"));
    key("asciicircum");
    checkEq("script preedit", preedit(ic), "^");
    frontend->call<ITestFrontend::pushCommitExpectation>("²");
    check("script digit consumed", key("2"));
    checkEq("script done", preedit(ic), "");

    // Escape gives the literal text.
    type("\\al");
    frontend->call<ITestFrontend::pushCommitExpectation>("\\al");
    check("escape consumed", key("Escape"));
    checkEq("escape clears preedit", preedit(ic), "");

    // Paging and clicking: the click index is relative to the visible page.
    type("\\a");
    const std::string firstOnPage = candidate(ic, 0);
    key("Next");
    const std::string secondPage = candidate(ic, 1);
    check("page changed", !secondPage.empty() && secondPage != firstOnPage);
    const auto text = secondPage.substr(0, secondPage.find("  "));
    frontend->call<ITestFrontend::pushCommitExpectation>(text);
    ic->inputPanel().candidateList()->candidate(1).select(ic);
    checkEq("click clears preedit", preedit(ic), "");

    // Focus-out: the engine abandons the composition, and fcitx5 commits
    // the client's visible preedit, so nothing typed is lost.
    type("\\be");
    frontend->call<ITestFrontend::pushCommitExpectation>("\\be");
    ic->focusOut();
    checkEq("focus-out clears preedit", preedit(ic), "");
    ic->focusIn();
    frontend->call<ITestFrontend::pushCommitExpectation>("β");
    type("\\beta");
    key("Return");

    frontend->call<ITestFrontend::destroyInputContext>(uuid);
}

} // namespace

int main() {
    std::setvbuf(stdout, nullptr, _IONBF, 0);
    // A private HOME and XDG dirs: nothing touches the user's session.
    char dir[] = "/tmp/inktex-fcitx5-test-XXXXXX";
    if (!mkdtemp(dir)) {
        std::perror("mkdtemp");
        return 1;
    }
    const std::string home = dir;
    for (const char *sub : {"config", "data", "cache", "run"}) {
        std::filesystem::create_directory(home + "/" + sub);
    }
    setenv("HOME", home.c_str(), 1);
    setenv("XDG_CONFIG_HOME", (home + "/config").c_str(), 1);
    setenv("XDG_DATA_HOME", (home + "/data").c_str(), 1);
    setenv("XDG_CACHE_HOME", (home + "/cache").c_str(), 1);
    setenv("XDG_RUNTIME_DIR", (home + "/run").c_str(), 1);
    unsetenv("DISPLAY");
    unsetenv("WAYLAND_DISPLAY");
    setenv("DBUS_SESSION_BUS_ADDRESS", "disabled:", 1);

    setupTestingEnvironment(INKTEX_TEST_BINARY_DIR,
                            {INKTEX_ADDON_DIR, FCITX5_ADDON_DIR},
                            {INKTEX_TEST_DATA_DIR});
    char arg0[] = "inktex-fcitx5-test";
    char arg1[] = "--disable=all";
    char arg2[] = "--enable=testim,testfrontend,testui,inktex";
    char *argv[] = {arg0, arg1, arg2};
    // INKTEX_FCITX5_LOG overrides fcitx5's log rule, e.g. "default=5".
    const char *rule = std::getenv("INKTEX_FCITX5_LOG");
    Log::setLogRule(rule ? rule : "default=3");
    int status = 0;
    {
        Instance instance(3, argv);
        instance.addonManager().registerDefaultLoader(nullptr);
        instance.eventDispatcher().schedule([&instance]() {
            run(&instance);
            instance.exit();
        });
        status = instance.exec();
    }
    std::filesystem::remove_all(home);
    if (status != 0) {
        std::printf("FAIL  instance exited with %d\n", status);
        return 1;
    }
    return failures == 0 ? 0 : 1;
}
