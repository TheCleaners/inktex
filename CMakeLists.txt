cmake_minimum_required(VERSION 3.25)
project(inktex VERSION 0.1.0 LANGUAGES C CXX)

# Project rule: C++ code targets C++20 or newer.
set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

include(GNUInstallDirs)
include(CTest)

# The Rust workspace, built by cargo through Corrosion. The toolchain comes
# from rust-toolchain.toml when rustup is in use.
find_package(Corrosion 0.5 REQUIRED)
# Sanitizers for the C and C++ code (fcitx5 addon, C ABI test), e.g.
# -DINKTEX_SANITIZE=address,undefined. Rust code linked into those
# binaries allocates through malloc, so LeakSanitizer sees its leaks too.
set(INKTEX_SANITIZE "" CACHE STRING
    "Comma-separated sanitizers for C/C++ code (address, undefined, …)")
if(INKTEX_SANITIZE)
  add_compile_options(-fsanitize=${INKTEX_SANITIZE} -fno-omit-frame-pointer
                      -fno-sanitize-recover=all)
  add_link_options(-fsanitize=${INKTEX_SANITIZE})
endif()

# The recognizer's ONNX Runtime backend links the system libonnxruntime.
option(INKTEX_ONNXRUNTIME "Build the ONNX Runtime recognition backend" ON)
if(INKTEX_ONNXRUNTIME)
  set(_features "")
else()
  set(_features NO_DEFAULT_FEATURES)
endif()
# The drawing pad needs GTK 4 and gtk4-layer-shell.
set(INKTEX_PAD AUTO CACHE STRING "Build the drawing pad (ON, OFF, AUTO)")
set(_pad_crate "")
if(NOT INKTEX_PAD STREQUAL "OFF")
  find_package(PkgConfig QUIET)
  if(PkgConfig_FOUND)
    pkg_check_modules(INKTEX_PAD_DEPS QUIET gtk4>=4.12 gtk4-layer-shell-0>=1.0)
  endif()
  if(INKTEX_PAD_DEPS_FOUND)
    # The settings window needs only GTK, but is built with the pad.
    set(_pad_crate inktex-pad inktex-settings)
  elseif(INKTEX_PAD STREQUAL "ON")
    message(FATAL_ERROR "INKTEX_PAD=ON needs GTK 4 and gtk4-layer-shell development files")
  endif()
endif()

corrosion_import_crate(MANIFEST_PATH "${CMAKE_SOURCE_DIR}/Cargo.toml"
                       CRATES inktex-ibus inktex-recognizer inktex-capi ${_pad_crate}
                       ${_features})

# --- C ABI (crates/inktex-capi): static library + generated header ------
find_program(CBINDGEN cbindgen)
if(CBINDGEN)
  set(INKTEX_CAPI_INCLUDE "${CMAKE_BINARY_DIR}/include")
  add_custom_command(
    OUTPUT "${INKTEX_CAPI_INCLUDE}/inktex.h"
    COMMAND "${CMAKE_COMMAND}" -E make_directory "${INKTEX_CAPI_INCLUDE}"
    COMMAND "${CBINDGEN}" --quiet
            --config "${CMAKE_SOURCE_DIR}/crates/inktex-capi/cbindgen.toml"
            --output "${INKTEX_CAPI_INCLUDE}/inktex.h"
            "${CMAKE_SOURCE_DIR}/crates/inktex-capi"
    DEPENDS "${CMAKE_SOURCE_DIR}/crates/inktex-capi/src/lib.rs"
            "${CMAKE_SOURCE_DIR}/crates/inktex-capi/cbindgen.toml"
    COMMENT "Generating inktex.h")
  add_custom_target(inktex_capi_header DEPENDS "${INKTEX_CAPI_INCLUDE}/inktex.h")
  add_library(inktex-capi INTERFACE)
  target_include_directories(inktex-capi INTERFACE "${INKTEX_CAPI_INCLUDE}")
  target_link_libraries(inktex-capi INTERFACE inktex_capi)
  add_dependencies(inktex-capi inktex_capi_header)
endif()

# --- fcitx5 addon (frontends/fcitx5) -------------------------------------
set(INKTEX_FCITX5 AUTO CACHE STRING "Build the fcitx5 addon (ON, OFF, AUTO)")
if(NOT INKTEX_FCITX5 STREQUAL "OFF")
  find_package(Fcitx5Core 5.1 QUIET)
  find_package(Fcitx5Module QUIET COMPONENTS DBus)
  if(Fcitx5Core_FOUND AND CBINDGEN)
    set(_fcitx5 ON)
  elseif(INKTEX_FCITX5 STREQUAL "ON")
    message(FATAL_ERROR "INKTEX_FCITX5=ON needs fcitx5 development files and cbindgen")
  endif()
endif()
if(_fcitx5)
  add_library(inktex-fcitx5 MODULE frontends/fcitx5/engine.cpp)
  set_target_properties(inktex-fcitx5 PROPERTIES PREFIX "lib"
                        CXX_VISIBILITY_PRESET hidden
                        LIBRARY_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/fcitx5")
  target_link_libraries(inktex-fcitx5 PRIVATE Fcitx5::Core inktex-capi)
  if(TARGET Fcitx5::Module::DBus)
    target_link_libraries(inktex-fcitx5 PRIVATE Fcitx5::Module::DBus)
  else()
    message(FATAL_ERROR "The fcitx5 addon needs fcitx5's D-Bus module headers")
  endif()
  # Keep the Rust library's symbols private to the module.
  target_link_options(inktex-fcitx5 PRIVATE "LINKER:--exclude-libs,ALL")
  configure_file(frontends/fcitx5/inktex-addon.conf.in
                 "${CMAKE_BINARY_DIR}/fcitx5/addon/inktex.conf" @ONLY)
  configure_file(frontends/fcitx5/inktex-im.conf
                 "${CMAKE_BINARY_DIR}/fcitx5/inputmethod/inktex.conf" COPYONLY)
  install(TARGETS inktex-fcitx5
          LIBRARY DESTINATION "${CMAKE_INSTALL_LIBDIR}/fcitx5"
          COMPONENT fcitx5)
  install(FILES "${CMAKE_BINARY_DIR}/fcitx5/addon/inktex.conf"
          DESTINATION "${CMAKE_INSTALL_DATADIR}/fcitx5/addon"
          COMPONENT fcitx5)
  install(FILES "${CMAKE_BINARY_DIR}/fcitx5/inputmethod/inktex.conf"
          DESTINATION "${CMAKE_INSTALL_DATADIR}/fcitx5/inputmethod"
          COMPONENT fcitx5)
endif()

# --- IBus frontend -------------------------------------------------------
set(INKTEX_IBUS_EXEC "${CMAKE_INSTALL_FULL_LIBEXECDIR}/inktex-ibus")
configure_file(dist/ibus/inktex.xml.in "${CMAKE_BINARY_DIR}/inktex.xml" @ONLY)

install(PROGRAMS $<TARGET_FILE:inktex-ibus>
        DESTINATION "${CMAKE_INSTALL_LIBEXECDIR}"
        COMPONENT ibus)
install(FILES "${CMAKE_BINARY_DIR}/inktex.xml"
        DESTINATION "${CMAKE_INSTALL_DATADIR}/ibus/component"
        COMPONENT ibus)
install(PROGRAMS $<TARGET_FILE:inktex-recognizer>
        DESTINATION "${CMAKE_INSTALL_BINDIR}"
        COMPONENT recognizer)
set(INKTEX_RECOGNIZER_EXEC "${CMAKE_INSTALL_FULL_BINDIR}/inktex-recognizer")
configure_file(dist/dbus/org.inktex.Recognizer.service.in
               "${CMAKE_BINARY_DIR}/org.inktex.Recognizer.service" @ONLY)
install(FILES "${CMAKE_BINARY_DIR}/org.inktex.Recognizer.service"
        DESTINATION "${CMAKE_INSTALL_DATADIR}/dbus-1/services"
        COMPONENT recognizer)

if(_pad_crate)
  install(PROGRAMS $<TARGET_FILE:inktex-pad>
          DESTINATION "${CMAKE_INSTALL_BINDIR}"
          COMPONENT pad)
  # On GNOME the Shell extension draws the pad; `inktex-pad --shell`,
  # started by D-Bus, holds its ink.
  set(INKTEX_PAD_EXEC "${CMAKE_INSTALL_FULL_BINDIR}/inktex-pad")
  configure_file(dist/dbus/org.inktex.Ink.service.in
                 "${CMAKE_BINARY_DIR}/org.inktex.Ink.service" @ONLY)
  install(FILES "${CMAKE_BINARY_DIR}/org.inktex.Ink.service"
          DESTINATION "${CMAKE_INSTALL_DATADIR}/dbus-1/services"
          COMPONENT pad)
  install(DIRECTORY frontends/gnome-shell/inktex@thecleaners.github.io
          DESTINATION "${CMAKE_INSTALL_DATADIR}/gnome-shell/extensions"
          COMPONENT pad)
  install(PROGRAMS $<TARGET_FILE:inktex-settings>
          DESTINATION "${CMAKE_INSTALL_BINDIR}"
          COMPONENT pad)
  install(FILES dist/org.inktex.Settings.desktop
          DESTINATION "${CMAKE_INSTALL_DATADIR}/applications"
          COMPONENT pad)
endif()

# --- Manual pages --------------------------------------------------------
# Sources in doc/man/ leave the .TH date and version empty; the installed
# pages get the version and a date (SOURCE_DATE_EPOCH when set, for
# reproducible builds).
string(TIMESTAMP INKTEX_MAN_DATE "%Y-%m-%d" UTC)
set(INKTEX_MANPAGES inktex.7 common inktex-ibus.1 ibus
                    inktex-recognizer.1 recognizer inktex-pad.1 pad
                    inktex-settings.1 pad)
set(INKTEX_MAN_OUTPUTS "")
while(INKTEX_MANPAGES)
  list(POP_FRONT INKTEX_MANPAGES _page _component)
  file(READ "${CMAKE_SOURCE_DIR}/doc/man/${_page}" _text)
  string(REGEX REPLACE "^(\\.TH [^ ]+ [0-9]) \"\" \"InkTeX\""
         "\\1 \"${INKTEX_MAN_DATE}\" \"InkTeX ${PROJECT_VERSION}\""
         _text "${_text}")
  file(WRITE "${CMAKE_BINARY_DIR}/man/${_page}" "${_text}")
  set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS
               "${CMAKE_SOURCE_DIR}/doc/man/${_page}")
  string(REGEX MATCH "[0-9]$" _section "${_page}")
  install(FILES "${CMAKE_BINARY_DIR}/man/${_page}"
          DESTINATION "${CMAKE_INSTALL_MANDIR}/man${_section}"
          COMPONENT ${_component})
  list(APPEND INKTEX_MAN_OUTPUTS "${CMAKE_BINARY_DIR}/man/${_page}")
endwhile()

install(FILES LICENSE-MIT LICENSE-APACHE README.md
        DESTINATION "${CMAKE_INSTALL_DOCDIR}"
        COMPONENT common)

# --- Tests (see doc/design/testing.md) -----------------------------------
# ctest -L unit         fast, no daemons
# ctest -L integration  real daemons; exit 77 = skipped (tool missing)
if(BUILD_TESTING)
  # Without the pad's system libraries, its crate is left out.
  set(_cargo_exclude "")
  if(NOT _pad_crate)
    set(_cargo_exclude --exclude inktex-pad --exclude inktex-settings)
  endif()
  add_test(NAME cargo_test
           COMMAND "${Rust_CARGO_CACHED}" test --workspace ${_cargo_exclude} --quiet
                   --manifest-path "${CMAKE_SOURCE_DIR}/Cargo.toml"
                   --target-dir "${CMAKE_BINARY_DIR}/cargo-test"
           WORKING_DIRECTORY "${CMAKE_SOURCE_DIR}")
  # Same rustc as the build, not whatever `rustc` PATH finds first.
  set_tests_properties(cargo_test PROPERTIES LABELS unit TIMEOUT 600
                       ENVIRONMENT "RUSTC=${Rust_COMPILER_CACHED}")

  # Installed man pages must format without warnings or style problems,
  # and every page in doc/man/ must be installed.
  file(GLOB _sources RELATIVE "${CMAKE_SOURCE_DIR}/doc/man"
       "${CMAKE_SOURCE_DIR}/doc/man/*.[1-9]")
  foreach(_name IN LISTS _sources)
    if(NOT "${CMAKE_BINARY_DIR}/man/${_name}" IN_LIST INKTEX_MAN_OUTPUTS)
      message(FATAL_ERROR "doc/man/${_name} is not in INKTEX_MANPAGES")
    endif()
  endforeach()
  find_program(GROFF groff)
  if(GROFF)
    foreach(_page IN LISTS INKTEX_MAN_OUTPUTS)
      get_filename_component(_name "${_page}" NAME)
      add_test(NAME "man_${_name}"
               COMMAND "${CMAKE_COMMAND}" -E env LC_ALL=C.UTF-8
                       "${GROFF}" -Tutf8 -k -man -ww -z -rCHECKSTYLE=3 "${_page}")
      set_tests_properties("man_${_name}" PROPERTIES LABELS unit
                           FAIL_REGULAR_EXPRESSION "warning|error|style")
    endforeach()
  endif()

  if(CBINDGEN)
    enable_language(C)
    add_executable(capi_test tests/capi/capi_test.c)
    target_link_libraries(capi_test PRIVATE inktex-capi)
    set_target_properties(capi_test PROPERTIES C_STANDARD 11 C_EXTENSIONS OFF)
    add_test(NAME capi_c COMMAND capi_test)
    set_tests_properties(capi_c PROPERTIES LABELS unit)
  endif()

  if(_fcitx5)
    find_package(Fcitx5ModuleTestFrontend QUIET)
    find_package(Fcitx5Utils QUIET)
    if(Fcitx5ModuleTestFrontend_FOUND)
      # fcitx5's own test addons come with its development files; the
      # test adds InkTeX's descriptors from the build tree (this directory
      # is used as fcitx5's package data directory).
      set(_data "${CMAKE_BINARY_DIR}/fcitx5")
      add_executable(fcitx5_addon_test frontends/fcitx5/test/addon_test.cpp)
      target_link_libraries(fcitx5_addon_test PRIVATE Fcitx5::Core
                            Fcitx5::Module::TestFrontend)
      target_compile_definitions(fcitx5_addon_test PRIVATE
        INKTEX_TEST_BINARY_DIR="${CMAKE_BINARY_DIR}"
        INKTEX_ADDON_DIR="${CMAKE_BINARY_DIR}/fcitx5"
        # fcitx5's own addons sit next to its core library.
        FCITX5_ADDON_DIR="$<TARGET_FILE_DIR:Fcitx5::Core>/fcitx5"
        INKTEX_TEST_DATA_DIR="${_data}")
      add_dependencies(fcitx5_addon_test inktex-fcitx5)
      add_test(NAME fcitx5_addon COMMAND fcitx5_addon_test)
      set_tests_properties(fcitx5_addon PROPERTIES LABELS integration TIMEOUT 60)
    endif()
  endif()

  # Memory checks (label memcheck): the C and C++ test programs under
  # Valgrind. Sanitized builds check them with ASan instead; the two do not
  # mix. Rust code is checked with `tools/memcheck.sh` (cargo tests under
  # Valgrind), since Rust's sanitizers need a nightly compiler.
  find_program(VALGRIND valgrind)
  if(VALGRIND AND NOT INKTEX_SANITIZE)
    set(_vg "${VALGRIND}" -q --leak-check=full
            --show-leak-kinds=definite,indirect
            --errors-for-leak-kinds=definite,indirect --error-exitcode=99)
    if(TARGET capi_test)
      add_test(NAME memcheck_capi_c COMMAND ${_vg} $<TARGET_FILE:capi_test>)
      set_tests_properties(memcheck_capi_c PROPERTIES LABELS memcheck TIMEOUT 300)
    endif()
    if(TARGET fcitx5_addon_test)
      add_test(NAME memcheck_fcitx5_addon
               COMMAND ${_vg} $<TARGET_FILE:fcitx5_addon_test>)
      set_tests_properties(memcheck_fcitx5_addon PROPERTIES
                           LABELS memcheck TIMEOUT 300)
    endif()
  endif()

  # TLA+ models (doc/formal), when the TLA+ tools are given.
  set(TLA2TOOLS_JAR "" CACHE FILEPATH "tla2tools.jar, to model-check doc/formal")
  if(TLA2TOOLS_JAR)
    add_test(NAME formal_models
             COMMAND "${CMAKE_SOURCE_DIR}/tools/check-models.sh" "${TLA2TOOLS_JAR}")
    set_tests_properties(formal_models PROPERTIES LABELS formal TIMEOUT 1800)
  endif()

  find_package(Python3 COMPONENTS Interpreter)
  if(Python3_Interpreter_FOUND)
    # Converting InkML and measuring with eval: no daemons, the stub backend.
    add_test(NAME eval
             COMMAND "${Python3_EXECUTABLE}" "${CMAKE_SOURCE_DIR}/tests/tools/eval_test.py"
                     $<TARGET_FILE:inktex-recognizer>)
    set_tests_properties(eval PROPERTIES LABELS unit TIMEOUT 120)
    set(_it "${CMAKE_SOURCE_DIR}/tests/integration")
    add_test(NAME ibus_engine
             COMMAND "${Python3_EXECUTABLE}" "${_it}/ibus_engine_test.py"
                     $<TARGET_FILE:inktex-ibus>)
    set_tests_properties(ibus_engine PROPERTIES
                         LABELS integration TIMEOUT 120 SKIP_RETURN_CODE 77)
    add_test(NAME recognizer_dbus
             COMMAND "${Python3_EXECUTABLE}" "${_it}/recognizer_dbus_test.py"
                     $<TARGET_FILE:inktex-recognizer>)
    set_tests_properties(recognizer_dbus PROPERTIES
                         LABELS integration TIMEOUT 120 SKIP_RETURN_CODE 77)
    if(_pad_crate)
      add_test(NAME gnome_shell
               COMMAND "${Python3_EXECUTABLE}" "${_it}/gnome_shell_test.py"
                       $<TARGET_FILE:inktex-ibus> $<TARGET_FILE:inktex-pad>
                       $<TARGET_FILE:inktex-recognizer>)
      set_tests_properties(gnome_shell PROPERTIES
                           LABELS integration TIMEOUT 180 SKIP_RETURN_CODE 77)
      add_test(NAME settings
               COMMAND "${Python3_EXECUTABLE}" "${_it}/settings_test.py"
                       $<TARGET_FILE:inktex-settings> $<TARGET_FILE:inktex-recognizer>)
      set_tests_properties(settings PROPERTIES
                           LABELS integration TIMEOUT 120 SKIP_RETURN_CODE 77)
      # The same in real applications; each skips when not installed.
      foreach(_browser firefox chromium)
        add_test(NAME gnome_${_browser}
                 COMMAND "${Python3_EXECUTABLE}" "${_it}/gnome_apps_test.py" ${_browser}
                         $<TARGET_FILE:inktex-ibus> $<TARGET_FILE:inktex-pad>
                         $<TARGET_FILE:inktex-recognizer>)
        set_tests_properties(gnome_${_browser} PROPERTIES
                             LABELS integration TIMEOUT 240 SKIP_RETURN_CODE 77)
      endforeach()
    endif()
    if(_fcitx5)
      # With the pad: drawing, candidates and committing through fcitx5.
      set(_pad_args "")
      if(_pad_crate)
        set(_pad_args $<TARGET_FILE:inktex-pad> $<TARGET_FILE:inktex-recognizer>)
      endif()
      foreach(_compositor sway kwin)
        add_test(NAME fcitx5_${_compositor}
                 COMMAND "${Python3_EXECUTABLE}" "${_it}/fcitx5_wayland_test.py"
                         ${_compositor}
                         "${CMAKE_BINARY_DIR}" "$<TARGET_FILE_DIR:Fcitx5::Core>/fcitx5"
                         ${_pad_args})
        set_tests_properties(fcitx5_${_compositor} PROPERTIES
                             LABELS integration TIMEOUT 120 SKIP_RETURN_CODE 77)
        # A sanitized addon loads into the system's fcitx5 only with the
        # sanitizer runtime preloaded.
        if(INKTEX_SANITIZE MATCHES "address")
          execute_process(COMMAND "${CMAKE_CXX_COMPILER}" -print-file-name=libasan.so
                          OUTPUT_VARIABLE _libasan OUTPUT_STRIP_TRAILING_WHITESPACE)
          set_property(TEST fcitx5_${_compositor} APPEND PROPERTY ENVIRONMENT
                       "INKTEX_TEST_FCITX5_PRELOAD=${_libasan}")
        endif()
      endforeach()
    endif()
    if(INKTEX_ONNXRUNTIME)
      # Needs an installed model (tools/fetch-texteller.sh) or
      # INKTEX_TEST_MODEL; skipped otherwise.
      add_test(NAME recognizer_model
               COMMAND "${Python3_EXECUTABLE}" "${_it}/recognizer_model_test.py"
                       $<TARGET_FILE:inktex-recognizer>
                       "${CMAKE_SOURCE_DIR}/tests/data/ink")
      set_tests_properties(recognizer_model PROPERTIES
                           LABELS "integration;model" TIMEOUT 600
                           SKIP_RETURN_CODE 77)
    endif()
  endif()
endif()
