"""Write random rules for appointments that repeat, and their days.

Checks src/ical.rs against python-dateutil:

    python contrib/rules.py /tmp/rules
    ISLE_RULES=/tmp/rules cargo test agrees_with -- --ignored
"""

import random
import signal
import sys
from datetime import datetime
from multiprocessing import Pool

from dateutil.rrule import rrulestr

DAYS = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"]
LAST = datetime(2029, 6, 15, 23, 59)


def some(choices, most):
    return ",".join(sorted({str(c) for c in random.choices(choices, k=random.randint(1, most))}))


def rule(start):
    every = random.choice(["DAILY", "WEEKLY", "MONTHLY", "YEARLY"])
    parts = [f"FREQ={every}"]
    if random.random() < 0.5:
        parts.append(f"INTERVAL={random.randint(1, 5)}")
    # dateutil wants a day to be all of them if there are weekdays with and
    # without a number, or also days of the month. The standard says any.
    numbered = every in ("MONTHLY", "YEARLY") and random.random() < 0.6
    if random.random() < 0.5:
        numbers = ["1", "2", "-1", "3", "+1", "-2", "5"] if numbered else [""]
        parts.append("BYDAY=" + some([random.choice(numbers) + d for d in DAYS], 3))
    else:
        numbered = False
    if random.random() < 0.35:
        parts.append("BYMONTH=" + some(range(1, 13), 3))
    if every != "WEEKLY" and not numbered and random.random() < 0.35:
        parts.append("BYMONTHDAY=" + some([*range(1, 32), -1, -2, -5], 3))
    # In the first week, dateutil only counts from the start.
    if "BY" in "".join(parts) and every != "WEEKLY" and random.random() < 0.25:
        parts.append("BYSETPOS=" + some([1, 2, -1, -2, 3], 2))
    if random.random() < 0.3:
        parts.append("WKST=" + random.choice(DAYS))
    end = random.random()
    if end < 0.25:
        parts.append(f"COUNT={random.randint(1, 30)}")
    elif end < 0.5:
        day = f"{random.randint(start.year, 2029)}{random.randint(1, 12):02}{random.randint(1, 28):02}"
        parts.append(f"UNTIL={day}T{random.choice(['093000', '092959', '235959'])}")
    return ";".join(parts)


def line(seed):
    random.seed(seed)
    start = datetime(random.randint(2018, 2027), random.randint(1, 12), random.randint(1, 28), 9, 30)
    if random.random() < 0.15:
        start = start.replace(month=random.choice([1, 3, 5, 7, 8, 10, 12]), day=random.randint(29, 31))
    text = rule(start)
    # It looks for a 31 February until the year 9999.
    signal.setitimer(signal.ITIMER_REAL, 0.05)
    try:
        found = rrulestr(text, dtstart=start).between(datetime(2000, 1, 1), LAST, inc=True)
    except TimeoutError:
        return None
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0)
    days = ",".join(str(d.date()) for d in found)
    return f"{start.isoformat()}|{text}|{LAST.date()}|{days}\n"


def late(*_):
    raise TimeoutError


def ready():
    signal.signal(signal.SIGALRM, late)


if __name__ == "__main__":
    with Pool(6, ready) as pool, open(sys.argv[1], "w") as out:
        lines = pool.map(line, range(int(sys.argv[2]) if len(sys.argv) > 2 else 4000), chunksize=50)
        out.writelines(l for l in lines if l)
        print(f"{lines.count(None)} of {len(lines)} rules took too long")
