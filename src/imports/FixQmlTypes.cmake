# SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
# SPDX-License-Identifier: CC0-1.0

# cmake -DINPUT=<qmltypes> -DOUTPUT=<qmltypes> -P FixQmlTypes.cmake
#
# Settings derives from QQmlPropertyMap through a C++ template, under a name
# that qmllint and qmlls do not know.

file(READ "${INPUT}" qmltypes)
string(REPLACE "prototype: \"SettingsBase\"" "prototype: \"QQmlPropertyMap\"" qmltypes "${qmltypes}")
file(WRITE "${OUTPUT}" "${qmltypes}")
