# SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
# SPDX-License-Identifier: CC0-1.0

# One cargo invocation builds settei-compile-schemas and the static library
# that src/imports/ links into the QML module.

find_program(CARGO_EXECUTABLE cargo REQUIRED)
get_target_property(_qmake Qt6::qmake IMPORTED_LOCATION)

set(_cargo_target_dir "${PROJECT_BINARY_DIR}/cargo")
if(CMAKE_BUILD_TYPE STREQUAL "Debug")
    set(_cargo_profile debug)
    set(_cargo_profile_flag "")
else()
    set(_cargo_profile release)
    set(_cargo_profile_flag --release)
endif()
set(_rust_library
    "${_cargo_target_dir}/${_cargo_profile}/${CMAKE_STATIC_LIBRARY_PREFIX}settei${CMAKE_STATIC_LIBRARY_SUFFIX}")
# cxx-qt writes the qmldir and the qmltypes here
set(_qml_export_dir "${_cargo_target_dir}/cxxqt/qml_modules/Liri/Settei")
set(_compile_schemas
    "${_cargo_target_dir}/${_cargo_profile}/settei-compile-schemas${CMAKE_EXECUTABLE_SUFFIX}")

# Always run: cargo tracks its own dependencies and is quick when up to date.
add_custom_target(settei_cargo
    COMMAND "${CMAKE_COMMAND}" -E env
            "QMAKE=${_qmake}"
            "CXX=${CMAKE_CXX_COMPILER}"
            "${CARGO_EXECUTABLE}" build ${_cargo_profile_flag} --lib --bin settei-compile-schemas
            --manifest-path "${PROJECT_SOURCE_DIR}/Cargo.toml"
            --target-dir "${_cargo_target_dir}"
    WORKING_DIRECTORY "${PROJECT_SOURCE_DIR}"
    BYPRODUCTS "${_rust_library}" "${_compile_schemas}"
               "${_qml_export_dir}/qmldir" "${_qml_export_dir}/plugin.qmltypes"
    COMMENT "Building the Rust code with cargo"
    USES_TERMINAL
    VERBATIM
)

install(PROGRAMS "${_compile_schemas}" DESTINATION "${CMAKE_INSTALL_BINDIR}")

# src/imports/ and tests/qml/ need these.
set(_cargo_target_dir "${_cargo_target_dir}" PARENT_SCOPE)
set(_cargo_profile_flag "${_cargo_profile_flag}" PARENT_SCOPE)
set(_rust_library "${_rust_library}" PARENT_SCOPE)
set(_qml_export_dir "${_qml_export_dir}" PARENT_SCOPE)
