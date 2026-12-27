"""ekbatan-py on the floats twin check: what it writes for a float in an event, and what its event
handler reads from the text the Rust port wrote (``decode`` of the payload, read with ``loads``,
into a dataclass with a ``float`` field).

    floats.py rust.floats.txt > python.floats.txt

Lines out:

- ``write<TAB>case<TAB>text``: the JSON ``dumps`` writes for the value of each double case, and
  for ``None`` (case ``null``);
- ``rust<TAB>kind<TAB>case<TAB>text<TAB>read``: each line of the Rust text, and what Python read:
  ``repr`` of the float, ``None``, or ``REFUSED`` and the exception's class.
"""

import math
import struct
import sys
from dataclasses import dataclass

from ekbatan._json import decode, dumps, loads


@dataclass
class Holder:
    value: float | None = None


DOUBLES = [
    ("nan", math.nan),
    ("negative-nan", struct.unpack(">d", bytes.fromhex("fff8000000000000"))[0]),
    ("infinity", math.inf),
    ("negative-infinity", -math.inf),
    ("zero", 0.0),
    ("negative-zero", -0.0),
    ("tenth", 0.1),
    ("one", 1.0),
    ("largest", sys.float_info.max),
    ("smallest", 5e-324),
    ("negative-large", -1.0e20),
    ("null", None),
]


def written(value: float | None) -> str:
    text = dumps(Holder(value))
    prefix = '{"value":'
    assert text.startswith(prefix) and text.endswith("}"), text
    return text[len(prefix) : -1]


def main() -> None:
    for case, value in DOUBLES:
        print(f"write\t{case}\t{written(value)}")
    with open(sys.argv[1], encoding="utf-8") as lines:
        for line in lines:
            kind, case, text = line.rstrip("\n").split("\t")
            try:
                read = decode(Holder, loads('{"value":' + text + "}")).value
                shown = repr(read)
            except Exception as e:  # noqa: BLE001 - every refusal is an answer here
                shown = "REFUSED " + type(e).__name__
            print(f"rust\t{kind}\t{case}\t{text}\t{shown}")


if __name__ == "__main__":
    main()
