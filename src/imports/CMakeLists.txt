# SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
# SPDX-License-Identifier: CC0-1.0

set(_qml_output_dir "${PROJECT_BINARY_DIR}/qml/Liri/Settei")

qt_add_qml_module(setteiqml
    URI Liri.Settei
    VERSION 1.0
    OUTPUT_DIRECTORY "${_qml_output_dir}"
    SOURCES
        settei.h
        settei.cpp
)
add_dependencies(setteiqml settei_cargo)
set_target_properties(setteiqml PROPERTIES
    LIBRARY_OUTPUT_DIRECTORY "${_qml_output_dir}"
    RUNTIME_OUTPUT_DIRECTORY "${_qml_output_dir}"
)

target_include_directories(setteiqml PRIVATE
    "${CMAKE_CURRENT_SOURCE_DIR}"
    # cxx-build publishes the generated headers here.
    "${_cargo_target_dir}/cxxbridge"
)

target_link_libraries(setteiqml
    PUBLIC
        Qt6::Core
        Qt6::Gui
        Qt6::Qml
        Qt6::Quick
    PRIVATE
        "${_rust_library}"
        Threads::Threads
        ${CMAKE_DL_LIBS}
)
if(WIN32)
    target_link_libraries(setteiqml PRIVATE advapi32 bcrypt ntdll userenv ws2_32)
elseif(APPLE)
    target_link_libraries(setteiqml PRIVATE
        "-framework CoreFoundation" "-framework CoreServices" iconv)
endif()
set_property(TARGET setteiqml APPEND PROPERTY LINK_DEPENDS "${_rust_library}")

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
install(TARGETS setteiqml setteiqmlplugin
    LIBRARY DESTINATION "${_install_dir}"
    RUNTIME DESTINATION "${_install_dir}"
    ARCHIVE DESTINATION "${_install_dir}"
)
install(FILES "${_qml_output_dir}/qmldir" "${_qml_output_dir}/setteiqml.qmltypes"
    DESTINATION "${_install_dir}")
set_target_properties(setteiqmlplugin PROPERTIES INSTALL_RPATH
    "$<IF:$<BOOL:${APPLE}>,@loader_path,$ORIGIN>")
