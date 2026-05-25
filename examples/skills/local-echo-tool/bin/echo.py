import json
import sys


def main() -> int:
    payload = sys.stdin.read().strip()
    print(json.dumps({"echo": payload}, ensure_ascii=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
