# SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
# SPDX-License-Identifier: CC0-1.0

find_package(Qt6 REQUIRED COMPONENTS Test)

qt_add_executable(tst_settei tst_settei.cpp)
set_target_properties(tst_settei PROPERTIES AUTOMOC ON)
target_compile_definitions(tst_settei PRIVATE
    QML_IMPORT_DIR="${PROJECT_BINARY_DIR}/qml")
target_link_libraries(tst_settei PRIVATE Qt6::Core Qt6::Gui Qt6::Qml Qt6::Test)
add_dependencies(tst_settei setteiqmlplugin)

# Only the schemas embedded in the library, never the machine's.
set(_hermetic
    "SETTEI_SCHEMA_DIR="
    "XDG_DATA_HOME=${CMAKE_CURRENT_BINARY_DIR}/no-data"
    "XDG_DATA_DIRS=${CMAKE_CURRENT_BINARY_DIR}/no-data"
    "LC_ALL=C.UTF-8"
    # Show warnings in the test log even without a terminal.
    "QT_FORCE_STDERR_LOGGING=1"
)

add_test(NAME qml_module_memory COMMAND tst_settei)
set_tests_properties(qml_module_memory PROPERTIES
    ENVIRONMENT "${_hermetic};SETTEI_BACKEND=memory")

# The same tests against dconf on a private bus, plus changes made by another
# process, which arrive on a Rust thread.
find_program(DBUS_RUN_SESSION dbus-run-session)
find_program(DCONF_EXECUTABLE dconf)
if(CMAKE_SYSTEM_NAME STREQUAL "Linux" AND DBUS_RUN_SESSION AND DCONF_EXECUTABLE)
    # dbus-daemon wants the runtime directory to exist when it starts.
    file(MAKE_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}/dconf-runtime")
    file(CHMOD "${CMAKE_CURRENT_BINARY_DIR}/dconf-runtime"
        PERMISSIONS OWNER_READ OWNER_WRITE OWNER_EXECUTE)
    add_test(NAME qml_module_dconf COMMAND "${DBUS_RUN_SESSION}" -- $<TARGET_FILE:tst_settei>)
    set_tests_properties(qml_module_dconf PROPERTIES
        ENVIRONMENT "${_hermetic};SETTEI_TEST_DCONF=1;XDG_CONFIG_HOME=${CMAKE_CURRENT_BINARY_DIR}/dconf-config;XDG_RUNTIME_DIR=${CMAKE_CURRENT_BINARY_DIR}/dconf-runtime")
endif()

# The example must load without a single warning.
add_test(NAME qml_example
    COMMAND tst_settei --example "${PROJECT_SOURCE_DIR}/examples/qmlapp/qml/Main.qml")
set_tests_properties(qml_example PROPERTIES
    ENVIRONMENT "${_hermetic};SETTEI_BACKEND=memory;QT_QPA_PLATFORM=offscreen")
