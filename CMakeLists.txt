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
corrosion_import_crate(MANIFEST_PATH "${CMAKE_SOURCE_DIR}/Cargo.toml"
                       CRATES inktex-ibus)

# --- IBus frontend -------------------------------------------------------
set(INKTEX_IBUS_EXEC "${CMAKE_INSTALL_FULL_LIBEXECDIR}/inktex-ibus")
configure_file(dist/ibus/inktex.xml.in "${CMAKE_BINARY_DIR}/inktex.xml" @ONLY)

install(PROGRAMS $<TARGET_FILE:inktex-ibus>
        DESTINATION "${CMAKE_INSTALL_LIBEXECDIR}"
        COMPONENT ibus)
install(FILES "${CMAKE_BINARY_DIR}/inktex.xml"
        DESTINATION "${CMAKE_INSTALL_DATADIR}/ibus/component"
        COMPONENT ibus)
# --- Manual pages --------------------------------------------------------
# Sources in doc/man/ leave the .TH date and version empty; the installed
# pages get the version and a date (SOURCE_DATE_EPOCH when set, for
# reproducible builds).
string(TIMESTAMP INKTEX_MAN_DATE "%Y-%m-%d" UTC)
set(INKTEX_MANPAGES inktex.7 common inktex-ibus.1 ibus)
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
  add_test(NAME cargo_test
           COMMAND "${Rust_CARGO_CACHED}" test --workspace --quiet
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

  find_package(Python3 COMPONENTS Interpreter)
  if(Python3_Interpreter_FOUND)
    set(_it "${CMAKE_SOURCE_DIR}/tests/integration")
    add_test(NAME ibus_engine
             COMMAND "${Python3_EXECUTABLE}" "${_it}/ibus_engine_test.py"
                     $<TARGET_FILE:inktex-ibus>)
    set_tests_properties(ibus_engine PROPERTIES
                         LABELS integration TIMEOUT 120 SKIP_RETURN_CODE 77)
  endif()
endif()
