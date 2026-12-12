// SPDX-FileCopyrightText: 2026 Pier Luigi Fiorini
// SPDX-License-Identifier: GPL-3.0-or-later

// What the tests need of Qt and cxx-qt-lib does not give to Rust.
#pragma once

#include <QtCore/QCoreApplication>
#include <QtCore/QMutex>
#include <QtCore/QMutexLocker>
#include <QtCore/QStringList>

#include <cstdio>

namespace settei_test {

struct Log
{
    QMutex mutex;
    QStringList warnings;
};

inline Log &log()
{
    static Log log;
    return log;
}

inline void handleMessage(QtMsgType type, const QMessageLogContext &, const QString &message)
{
    std::fprintf(stderr, "%s\n", qPrintable(message));
    if (type != QtDebugMsg && type != QtInfoMsg) {
        const QMutexLocker locker(&log().mutex);
        log().warnings.append(message);
    }
}

// Collect what Qt warns about, from now on.
inline void captureWarnings()
{
    qInstallMessageHandler(handleMessage);
}

inline QStringList takeWarnings()
{
    const QMutexLocker locker(&log().mutex);
    return std::exchange(log().warnings, {});
}

inline void processEvents()
{
    QCoreApplication::processEvents();
}

} // namespace settei_test
