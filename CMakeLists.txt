# SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
# SPDX-License-Identifier: CC0-1.0

# Builds the Liri.Settei QML module: cargo builds the Rust core and the
# cxx glue as a static library, CMake builds the Qt side and links the plugin.
# The settei-compile-schemas tool is built by the same cargo invocation and
# installed too. Works stand-alone or through add_subdirectory().

cmake_minimum_required(VERSION 3.22)

project(Settei
    DESCRIPTION "Settings storage written in Rust, with a Qt 6 QML module"
    VERSION 0.1.0
    LANGUAGES C CXX
)

# -- Options ------------------------------------------------------------------

## Build tests option:
option(SETTEI_BUILD_TESTS "Build the QML module tests" ${PROJECT_IS_TOP_LEVEL})

# -- C++ ----------------------------------------------------------------------

## Enable C++23:
set(CMAKE_CXX_STANDARD 23)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

## Position independent code:
set(CMAKE_POSITION_INDEPENDENT_CODE ON)

# -- Qt -----------------------------------------------------------------------

## Find required packages: Qt6 and Threads
find_package(Qt6 6.5 REQUIRED COMPONENTS Core Gui Qml Quick)
find_package(Threads REQUIRED)
qt_standard_project_setup(REQUIRES 6.5)

## Enable Qt features:
set(CMAKE_AUTOMOC ON)
set(CMAKE_AUTOMOC_PATH_PREFIX ON)

## QML module output directory:
set(QT_QML_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/qml_modules")
list(APPEND QML_DIRS "${QT_QML_OUTPUT_DIRECTORY}")

## Set QT_INSTALL_QML on UNIX systems:
if(UNIX)
    include(GNUInstallDirs)

    if("${QT_INSTALL_QML}" STREQUAL "")
        set(QT_INSTALL_QML "${CMAKE_INSTALL_LIBDIR}/qml")
    endif()
endif()

## Set QML install directory:
set(QML_INSTALL_DIR "${QT_INSTALL_QML}" CACHE STRING "")
message("QML_INSTALL_DIR: ${QML_INSTALL_DIR}")

## QML import path:
if(NOT QML_IMPORT_PATH)
    set(QML_IMPORT_PATH ${PROJECT_SOURCE_DIR}/bin CACHE STRING "" FORCE)
endif()

# -- QML module ---------------------------------------------------------------

# Defines the cargo target and library path that src/imports/ uses.
add_subdirectory(src/compile-schemas)
add_subdirectory(src/imports)

# -- Tests --------------------------------------------------------------------

if(SETTEI_BUILD_TESTS)
    enable_testing()
    add_subdirectory(tests/qml_module)
endif()
