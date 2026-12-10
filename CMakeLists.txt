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
