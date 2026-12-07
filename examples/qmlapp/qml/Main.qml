// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

// Example application for Liri.Settei.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Liri.Settei 1.0

ApplicationWindow {
    id: window

    width: 560
    height: 760
    visible: true
    title: settings.greeting

    // Every key of the schema is a property, in camelCase
    // (color-scheme -> colorScheme).
    Settings {
        id: settings

        schema: "org.example.desktop.interface"
    }

    // Stored values are already loaded by the time this runs.
    Component.onCompleted: settings.launchCount += 1

    // summary() and description() are functions, so bindings must read
    // settings.locale to be re-evaluated when the language changes.
    function summaryOf(key: string): string {
        settings.locale;
        return settings.summary(key);
    }

    function descriptionOf(key: string): string {
        settings.locale;
        return settings.description(key);
    }

    component SettingRow: ColumnLayout {
        id: row

        required property string key
        default property alias editor: editorSlot.data

        Layout.fillWidth: true
        spacing: 2

        RowLayout {
            Layout.fillWidth: true

            Label {
                Layout.fillWidth: true
                font.bold: true
                text: window.summaryOf(row.key)
                elide: Text.ElideRight
            }
            RowLayout {
                id: editorSlot
            }
            ToolButton {
                text: "Reset"
                ToolTip.visible: hovered
                ToolTip.text: "Restore the default value"
                onClicked: settings.reset(row.key)
            }
        }
        Label {
            Layout.fillWidth: true
            text: window.descriptionOf(row.key)
            wrapMode: Text.Wrap
            opacity: 0.7
        }
    }

    header: ToolBar {
        RowLayout {
            anchors.fill: parent
            anchors.leftMargin: 12
            anchors.rightMargin: 12

            Label {
                Layout.fillWidth: true
                text: settings.greeting
                font.pointSize: 14
            }
            ComboBox {
                model: ["en_US", "it_IT", "fr_FR"]
                currentIndex: Math.max(0, model.findIndex(
                    name => name.slice(0, 2) === settings.locale.slice(0, 2).toLowerCase()))
                onActivated: settings.locale = currentText
            }
        }
    }

    ScrollView {
        id: scroll

        anchors.fill: parent
        contentWidth: availableWidth

        ColumnLayout {
            x: 12
            y: 12
            width: scroll.availableWidth - 24
            spacing: 14

            SettingRow {
                key: "colorScheme"

                // An enum key holds a number; its values are in ColorScheme.
                ComboBox {
                    textRole: "text"
                    valueRole: "value"
                    model: [
                        { text: "default", value: settings.ColorScheme.Default },
                        { text: "prefer-dark", value: settings.ColorScheme.PreferDark },
                        { text: "prefer-light", value: settings.ColorScheme.PreferLight }
                    ]
                    currentIndex: model.findIndex(item => item.value === settings.colorScheme)
                    onActivated: settings.colorScheme = currentValue
                }
            }

            SettingRow {
                key: "accentColor"

                ComboBox {
                    model: ["blue", "green", "orange", "purple"]
                    currentIndex: model.indexOf(settings.accentColor)
                    onActivated: settings.accentColor = currentText
                }
            }

            SettingRow {
                key: "highlightColor"

                Rectangle {
                    implicitWidth: 24
                    implicitHeight: 24
                    color: settings.highlightColor
                }
                TextField {
                    text: settings.highlightColor
                    onEditingFinished: {
                        if (text !== settings.highlightColor.toString())
                            settings.highlightColor = text;
                    }
                }
            }

            SettingRow {
                key: "clockShowSeconds"

                Switch {
                    checked: settings.clockShowSeconds
                    onToggled: settings.clockShowSeconds = checked
                }
            }

            SettingRow {
                key: "cursorSize"

                SpinBox {
                    from: 16
                    to: 96
                    value: settings.cursorSize
                    onValueModified: settings.cursorSize = value
                }
            }

            SettingRow {
                key: "textScalingFactor"

                Label {
                    text: settings.textScalingFactor.toFixed(2)
                }
                Slider {
                    from: 0.5
                    to: 3.0
                    stepSize: 0.05
                    value: settings.textScalingFactor
                    onMoved: settings.textScalingFactor = value
                }
            }

            SettingRow {
                key: "fontName"

                TextField {
                    text: settings.fontName
                    onEditingFinished: settings.fontName = text
                }
            }

            SettingRow {
                key: "greeting"

                TextField {
                    text: settings.greeting
                    onEditingFinished: {
                        // Do not turn the localized default into a user value.
                        if (text !== settings.greeting)
                            settings.greeting = text;
                    }
                }
            }

            SettingRow {
                key: "favoriteApps"

                TextField {
                    implicitWidth: 260
                    text: settings.favoriteApps.join(", ")
                    onEditingFinished: {
                        if (text !== settings.favoriteApps.join(", "))
                            settings.favoriteApps = text.split(",").map(s => s.trim()).filter(s => s);
                    }
                }
            }

            SettingRow {
                key: "idleDelay"

                SpinBox {
                    from: 0
                    to: 3600
                    stepSize: 30
                    editable: true
                    value: settings.idleDelay
                    onValueModified: settings.idleDelay = value
                }
            }

            SettingRow {
                key: "launchCount"

                Label {
                    text: settings.launchCount
                }
                Button {
                    text: "+1"
                    onClicked: settings.launchCount += 1
                }
            }
        }
    }
}
