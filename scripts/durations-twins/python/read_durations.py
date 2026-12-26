"""ekbatan-py reads the durations the Rust port wrote, as its event handler reads an event:
``decode`` of the payload, read with ``loads``, into a dataclass with a ``timedelta`` field.

    read_durations.py rust.durations.txt > python.durations.txt

Each line of the input is ``seconds,nanos<TAB>json``; each line out adds what Python read: the
whole duration in microseconds, ``NULL``, or ``REFUSED`` and the exception's class.
"""

import sys
from dataclasses import dataclass
from datetime import timedelta

from ekbatan._json import decode, loads


@dataclass
class Holder:
    value: timedelta | None = None


def main() -> None:
    with open(sys.argv[1], encoding="utf-8") as lines:
        for line in lines:
            parts, text = line.rstrip("\n").split("\t")
            try:
                value = decode(Holder, loads('{"value":' + text + "}")).value
                if value is None:
                    shown = "NULL"
                else:
                    shown = str((value.days * 86400 + value.seconds) * 1_000_000 + value.microseconds)
            except Exception as e:  # noqa: BLE001 - every refusal is an answer here
                shown = "REFUSED " + type(e).__name__
            print(f"{parts}\t{text}\t{shown}")


if __name__ == "__main__":
    main()
