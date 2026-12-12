# SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
# SPDX-License-Identifier: CC0-1.0

# The tests are written in Rust: cargo builds and runs them against the module
# built here, so the project is built first.

get_target_property(_qmake Qt6::qmake IMPORTED_LOCATION)

# Only the schemas embedded in the library, never the machine's.
set(_hermetic
    "SETTEI_SCHEMA_DIR="
    "XDG_DATA_HOME=${CMAKE_CURRENT_BINARY_DIR}/no-data"
    "XDG_DATA_DIRS=${CMAKE_CURRENT_BINARY_DIR}/no-data"
    "LC_ALL=C.UTF-8"
    # Show warnings in the test log even without a terminal.
    "QT_FORCE_STDERR_LOGGING=1"
    "QT_QPA_PLATFORM=offscreen"
)

# settei_add_qml_test(<name> <cargo test> [<wrapper>...]) adds the test <name>,
# which runs <cargo test>.rs, under <wrapper> if given.
function(settei_add_qml_test name test)
    add_test(NAME ${name} COMMAND "${CMAKE_COMMAND}" -E env
        "QMAKE=${_qmake}"
        "CXX=${CMAKE_CXX_COMPILER}"
        "SETTEI_QML_DIR=${PROJECT_BINARY_DIR}/qml"
        ${ARGN}
        "${CARGO_EXECUTABLE}" test ${_cargo_profile_flag}
        --package settei-qml-tests --test ${test}
        --manifest-path "${PROJECT_SOURCE_DIR}/Cargo.toml"
        --target-dir "${_cargo_target_dir}"
    )
    set_tests_properties(${name} PROPERTIES
        ENVIRONMENT "${_hermetic}"
        WORKING_DIRECTORY "${PROJECT_SOURCE_DIR}"
    )
endfunction()

settei_add_qml_test(qml_module_memory settings)
set_property(TEST qml_module_memory APPEND PROPERTY ENVIRONMENT "SETTEI_BACKEND=memory")

# The same tests against dconf on a private bus, plus changes made by another
# process, which arrive on a Rust thread.
find_program(DBUS_RUN_SESSION dbus-run-session)
find_program(DCONF_EXECUTABLE dconf)
if(CMAKE_SYSTEM_NAME STREQUAL "Linux" AND DBUS_RUN_SESSION AND DCONF_EXECUTABLE)
    # dbus-daemon wants the runtime directory to exist when it starts.
    file(MAKE_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}/dconf-runtime")
    file(CHMOD "${CMAKE_CURRENT_BINARY_DIR}/dconf-runtime"
        PERMISSIONS OWNER_READ OWNER_WRITE OWNER_EXECUTE)
    settei_add_qml_test(qml_module_dconf settings "${DBUS_RUN_SESSION}" --)
    set_property(TEST qml_module_dconf APPEND PROPERTY ENVIRONMENT
        "SETTEI_TEST_DCONF=1"
        "XDG_CONFIG_HOME=${CMAKE_CURRENT_BINARY_DIR}/dconf-config"
        "XDG_RUNTIME_DIR=${CMAKE_CURRENT_BINARY_DIR}/dconf-runtime")
endif()

# The example must load without a single warning.
settei_add_qml_test(qml_example example)
set_property(TEST qml_example APPEND PROPERTY ENVIRONMENT "SETTEI_BACKEND=memory")
