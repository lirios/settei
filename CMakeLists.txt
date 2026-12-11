# SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
# SPDX-License-Identifier: CC0-1.0

# Builds the Liri.Settei QML module: cargo builds the Rust core and the
# cxx glue as a static library, CMake builds the Qt side and links the plugin.
# The settei-compile-schemas tool is built by the same cargo invocation and
# installed too. Works stand-alone or through add_subdirectory().

cmake_minimum_required(VERSION 3.25)

project(Settei
    DESCRIPTION "Settings storage written in Rust, with a Qt 6 QML module"
    VERSION 0.1.0
    LANGUAGES C CXX
)

## Add some paths to check for CMake modules:
list(APPEND CMAKE_MODULE_PATH
    "${CMAKE_CURRENT_SOURCE_DIR}/cmake-shared"
)

# -- Options ------------------------------------------------------------------

## Build tests option:
option(SETTEI_BUILD_TESTS "Build the QML module tests" ON)

# -- Prefix -------------------------------------------------------------------

## Configure installation paths for shell scripts:
if(PROJECT_IS_TOP_LEVEL)
    include(LiriPrefix)
endif()

# -- C++ ----------------------------------------------------------------------

## C++ standard and compiler settings:
include(LiriSetup)

## Treat warnings as errors:
add_compile_options(-Wall -Wextra -Werror)

# -- Qt -----------------------------------------------------------------------

## Find required packages: Qt6 and Threads
find_package(Qt6 6.5 REQUIRED COMPONENTS Core Gui Qml Quick)
find_package(Threads REQUIRED)
qt_standard_project_setup(REQUIRES 6.5)

## Enable Qt features:
set(CMAKE_AUTOMOC ON)
set(CMAKE_AUTOMOC_PATH_PREFIX ON)

# -- QML module ---------------------------------------------------------------

# Defines the cargo target and library path that src/imports/ uses.
add_subdirectory(src/compile-schemas)
add_subdirectory(src/imports)

# -- Tests --------------------------------------------------------------------

if(SETTEI_BUILD_TESTS)
    enable_testing()
    add_subdirectory(tests/qml_module)
endif()
