"""Runs aqtinstall 3.3.0 with a fix for Qt 6.8 and newer on Windows desktop.

aqtinstall 3.3.0 builds the wrong repository path for these versions
(`qt6_6121/qt6_6121/Updates.xml` instead of `qt6_6121/qt6_6121_msvc2022_64/Updates.xml`), so
the Qt installation fails to find its package list. This patches the folder name for the MSVC
architectures and then runs aqt as usual:

    python packaging/aqt_patched.py install-qt windows desktop 6.12.1 win64_msvc2022_64 ...

Drop this file when an aqtinstall release fixes the path (check before bumping its version).
"""

import sys

from aqt import main, metadata

_original = metadata.QtRepoProperty.extension_for_arch


def _patched(architecture, is_version_ge_6):
    if is_version_ge_6 and architecture.startswith("win64_msvc"):
        return architecture[len("win64_"):]
    return _original(architecture, is_version_ge_6)


metadata.QtRepoProperty.extension_for_arch = staticmethod(_patched)

if __name__ == "__main__":
    sys.exit(main())
