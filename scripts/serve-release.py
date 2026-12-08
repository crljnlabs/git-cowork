#!/usr/bin/env python3
"""Serves a folder as a stand-in for GitHub's releases, to test install.sh
and install.ps1 without a real release:

    DIR/releases              [{"tag_name": "v0.1.0"}]   (the API's release list)
    DIR/v0.1.0/FILE           a release file
    DIR/v0.1.0/FILE.sha256

    python3 scripts/serve-release.py DIR [PORT]      (default port 18765)
    GIT_COWORK_API_BASE=http://127.0.0.1:18765 GIT_COWORK_DOWNLOAD_BASE=http://127.0.0.1:18765 bash install.sh

Files without an extension go out as JSON, as the API's do (PowerShell's
Invoke-RestMethod only parses it then). Listens on 127.0.0.1 only.
"""

import functools
import http.server
import sys


def main() -> None:
    folder = sys.argv[1]
    port = int(sys.argv[2]) if len(sys.argv) > 2 else 18765
    handler = http.server.SimpleHTTPRequestHandler
    handler.extensions_map = {**handler.extensions_map, "": "application/json"}
    http.server.test(functools.partial(handler, directory=folder), port=port, bind="127.0.0.1")


if __name__ == "__main__":
    main()
