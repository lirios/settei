# SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
# SPDX-License-Identifier: CC0-1.0

# Links the plugin from the static library that cargo builds, because a Rust
# cdylib hides the two symbols Qt looks for.

set(_qml_output_dir "${PROJECT_BINARY_DIR}/qml/Liri/Settei")

# CMake wants a source to link a library
set(_source "${CMAKE_CURRENT_BINARY_DIR}/setteiqmlplugin.cpp")
file(WRITE "${_source}" "// The code is in ${_rust_library}\n")

add_library(setteiqmlplugin MODULE "${_source}")
set_target_properties(setteiqmlplugin PROPERTIES
    OUTPUT_NAME Liri_Settei
    AUTOMOC OFF
    AUTOUIC OFF
    AUTORCC OFF
    LIBRARY_OUTPUT_DIRECTORY "${_qml_output_dir}"
    RUNTIME_OUTPUT_DIRECTORY "${_qml_output_dir}"
    LINK_DEPENDS "${_rust_library}"
)
# Qt names plugins without a prefix on Windows only
if(WIN32)
    set_target_properties(setteiqmlplugin PROPERTIES PREFIX "")
endif()
target_link_libraries(setteiqmlplugin PRIVATE
    # Cargo bundled the C++ side of cxx-qt into the archive, which nothing else
    # references
    "$<LINK_LIBRARY:WHOLE_ARCHIVE,${_rust_library}>"
    Qt6::Core
    Qt6::Gui
    Qt6::Qml
    Threads::Threads
    ${CMAKE_DL_LIBS}
)
add_dependencies(setteiqmlplugin settei_cargo)

# Only the plugin entry points are visible, not everything in the archive
if(APPLE)
    target_link_libraries(setteiqmlplugin PRIVATE
        "-framework CoreFoundation" "-framework CoreServices" iconv)
    target_link_options(setteiqmlplugin PRIVATE
        "LINKER:-exported_symbol,_qt_plugin_instance"
        "LINKER:-exported_symbol,_qt_plugin_query_metadata_v2")
elseif(WIN32)
    target_link_libraries(setteiqmlplugin PRIVATE advapi32 bcrypt ntdll userenv ws2_32)
else()
    set(_version_script "${CMAKE_CURRENT_BINARY_DIR}/setteiqmlplugin.map")
    file(WRITE "${_version_script}"
        "{ global: qt_plugin_instance; qt_plugin_query_metadata_v2; local: *; };\n")
    target_link_libraries(setteiqmlplugin PRIVATE m)
    target_link_options(setteiqmlplugin PRIVATE
        "LINKER:--version-script=${_version_script}"
        # A module would otherwise link with symbols missing, and fail to load
        "LINKER:--no-undefined")
    set_property(TARGET setteiqmlplugin APPEND PROPERTY LINK_DEPENDS "${_version_script}")
endif()

add_custom_command(TARGET setteiqmlplugin POST_BUILD
    COMMAND "${CMAKE_COMMAND}" -E copy_if_different "${_qml_export_dir}/qmldir" "${_qml_output_dir}"
    COMMAND "${CMAKE_COMMAND}"
        "-DINPUT=${_qml_export_dir}/plugin.qmltypes"
        "-DOUTPUT=${_qml_output_dir}/plugin.qmltypes"
        -P "${CMAKE_CURRENT_SOURCE_DIR}/FixQmlTypes.cmake"
    VERBATIM
)

# -- Example ------------------------------------------------------------------

find_program(QML_RUNTIME NAMES qml6 qml HINTS "${QT6_INSTALL_PREFIX}/${QT6_INSTALL_BINS}")
if(QML_RUNTIME)
    add_custom_target(run-example
        COMMAND "${QML_RUNTIME}" -I "${PROJECT_BINARY_DIR}/qml"
                "${PROJECT_SOURCE_DIR}/examples/qmlapp/qml/Main.qml"
        DEPENDS setteiqmlplugin
        USES_TERMINAL
        VERBATIM
    )
endif()

set(_install_dir "${CMAKE_INSTALL_FULL_QMLDIR}/Liri/Settei")
install(TARGETS setteiqmlplugin
    LIBRARY DESTINATION "${_install_dir}"
    RUNTIME DESTINATION "${_install_dir}"
)
install(FILES "${_qml_output_dir}/qmldir" "${_qml_output_dir}/plugin.qmltypes"
    DESTINATION "${_install_dir}")
