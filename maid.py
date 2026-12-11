import sys
import os

from backend import run


if __name__ == "__main__":
    if sys.argv[1:2] == ["board"]:
        sys.exit(run("board", sys.argv[2:]))
    if sys.argv[1:2] == ["register"]:
        sys.exit(run("inbox", ["register", *sys.argv[2:]]))
    if sys.argv[1:2] == ["doctor"]:
        args = sys.argv[2:]
        import argparse
        parser = argparse.ArgumentParser(
            prog="maid doctor", add_help=False,
            description="Check the AWO backend and the project's local reporting route.",
        )
        if args in (["--help"], ["-h"]):
            parser.add_argument("-h", "--help", action="help", help="show this help and exit")
            parser.add_argument("--index", metavar="FILE", help="check reporting routes in the project index")
            parser.add_argument("--lanes", nargs="?", metavar="FILE",
                                help="discover local clients, or validate an existing lanes file")
            parser.parse_args(args)
        from pathlib import Path
        default_index = Path.cwd() / "projects.json"
        parser.add_argument("--index", default=os.environ.get("MAID_PROJECT_INDEX") or
                            (str(default_index) if default_index.is_file() else None))
        settings, rest = parser.parse_known_args(args)
        if settings.index:
            rc = run("inbox", ["doctor", "--index", settings.index])
            if rc:
                sys.exit(rc)
            sys.argv[2:] = rest
        elif not args:
            print("Report route: no project index selected; use --index or MAID_PROJECT_INDEX.", flush=True)
    if sys.argv[1:2] == ["inbox"]:
        sys.exit(run("inbox", sys.argv[2:]))
    if sys.argv[1:2] == ["doctor"] and any(
            arg == "--lanes" or arg.startswith("--lanes=") for arg in sys.argv[2:]):
        import json
        import lanes
        if sys.argv[2:] == ["--lanes"]:
            sys.exit(run("discover-cli", []))
        try:
            lanes_path, rest = lanes._extract_flag(sys.argv[2:], "--lanes")
            if rest:
                raise lanes.LaneError("Unexpected doctor arguments: " + " ".join(rest))
            config = lanes.load_lanes(lanes_path)
        except (lanes.LaneError, OSError, ValueError) as exc:
            print("Lane error: " + str(exc), file=sys.stderr)
            sys.exit(2)
        print(json.dumps({"valid": True, "lanes": sorted(config["lanes"]), "authorized": False}))
        sys.exit(0)
    if sys.argv[1:2] == ["request"] and any(
            arg == "--query" or arg.startswith("--query=") for arg in sys.argv[2:]):
        from evidence_request import main
        sys.exit(main(sys.argv[2:]))
    if sys.argv[1:2] == ["study"]:
        from study import main
        sys.exit(main(sys.argv[2:]))
    if sys.argv[1:2] == ["shared"]:
        from shared_schedule import main
        sys.exit(main(sys.argv[2:]))
    if sys.argv[1:2] == ["runs"]:
        from run_index import main
        sys.exit(main(sys.argv[2:]))
    if sys.argv[1:] in ([], ["--help"], ["-h"]):
        print("MAID: board --index FILE [--refresh SECONDS] | inbox --help | study --help | doctor | request | direct | --thread DIR chat/start/status | runs --help | shared --help")
        sys.exit(0)
    sys.exit(run("maid", sys.argv[1:]))
