#!/usr/bin/env python3
"""What the lines of section 8 of docs/plan/generality-test.md can tell apart.

    python3 tools/method/rounds.py            every table: 1 to 6 in the order of
                                              docs/method/reviews/2027-01-02-the-rounds.md,
                                              7 to 9 for docs/design/0039-method.md
    python3 tools/method/rounds.py check      the arithmetic against numbers that
                                              were worked out elsewhere, and against
                                              a simulation; ends with 1 when one differs

Everything is worked out exactly; only `check` throws dice. Needs nothing but
Python.

Two ways are used to say how the rules without an answer come about on a
system nobody has seen. `alone`: each rule for itself, as if by a coin. `by
causes`: a cause takes several rules with it, as on the eight systems that
were looked at for the first time before 0.1.0 (TAKEN); how many causes a
system has is left to chance (Poisson). The second is how it was: one line of a
script of Yocto took 19 rules with it.
"""
import sys
from math import ceil, comb, exp, lgamma, log

# First looks at systems nothing had been mended for (section 8.1 of the plan):
# rules that see, rules that apply.
FIRST_LOOKS = {"Yocto": (7, 29), "openEuler": (17, 29), "Vega": (17, 22), "Amazon Linux": (23, 29),
               "Gentoo": (24, 29), "IPFire": (25, 29), "Photon OS": (27, 29), "Azud": (22, 23)}
# How many rules each cause took there. From docs/experiments/
# 2026-12-26-generality-mend.md and 2026-12-29-built-with-and-without.md; of
# the twelve of openEuler the record says "several each", and they are shared
# out here.
TAKEN = {"Yocto": [19, 1, 1, 1], "openEuler": [4, 3, 2, 1, 1, 1], "Vega": [3, 1, 1], "Amazon Linux": [6],
         "Gentoo": [3, 1, 1], "IPFire": [3, 1], "Photon OS": [2], "Azud": [1]}
# Causes that nobody had seen before, on the first looks that somebody judged,
# in the order of the looks (the first of the two records; what came out of the
# same system later is not counted, nor one that had been seen before: one each
# of Photon OS and IPFire).
NEW_CAUSES = {"Amazon Linux": 3, "Gentoo": 6, "Yocto": 3, "openEuler": 7, "Photon OS": 6, "IPFire": 5}
# How many systems the rules had been mended by before each of those looks. The
# first two were looked at with the same rules.
SYSTEMS_BEFORE = {"Amazon Linux": 8, "Gentoo": 8, "Yocto": 10, "openEuler": 11, "Photon OS": 12, "IPFire": 13}
# The kinds of fault in the table of the same record, and those of them that
# the mending itself had brought.
KINDS_SEEN, KINDS_MADE = 62, 7
# The rules that apply on the four systems of a round: two that are drawn, two
# that are built.
A_ROUND = (29, 28, 23, 22)
ROUNDS = 3


def at_most(k, n, p):
    """The chance of k or fewer among n, each with the chance p."""
    return 0.0 if k < 0 else sum(comb(n, i) * p ** i * (1 - p) ** (n - i) for i in range(0, min(k, n) + 1))


def upper(k, n, left=0.05):
    """The largest chance that is still compatible with k among n."""
    low, high = k / n, 1.0
    for _ in range(80):
        middle = (low + high) / 2
        low, high = (middle, high) if at_most(k, n, middle) > left else (low, middle)
    return high


def lower(k, n, left=0.05):
    return 1 - upper(n - k, n, left)


def without(n):
    """So many of n rules may have no answer when nine in ten are wanted."""
    return n - ceil(0.9 * n - 1e-9)


def sizes():
    all_of = [size for those in TAKEN.values() for size in those]
    return {size: all_of.count(size) / len(all_of) for size in set(all_of)}


def by_causes(rate, n, how=None):
    """The chances of 0, 1, ... n rules without an answer, when a system has
    `rate` causes on average (Panjer's recursion for a compound Poisson)."""
    how = how or sizes()
    out = [exp(-rate)]
    for k in range(1, n):
        out.append(rate / k * sum(size * share * out[k - size] for size, share in how.items() if size <= k))
    return out + [max(0.0, 1 - sum(out))]


def rate_for(share, n, how=None):
    low, high = 0.0, 60.0
    for _ in range(80):
        middle = (low + high) / 2
        mean = sum(i * chance for i, chance in enumerate(by_causes(middle, n, how))) / n
        low, high = (middle, high) if mean < 1 - share else (low, middle)
    return low


def one_system(share, n, causes, how=None):
    """The chance that nine in ten rules have an answer on a system, for a tool
    that gives so large a share of the answers on systems like it."""
    if causes:
        return sum(by_causes(rate_for(share, n, how), n, how)[:without(n) + 1])
    return at_most(without(n), n, 1 - share)


def product(those):
    out = 1.0
    for one in those:
        out *= one
    return out


def in_rounds(chance, rounds=ROUNDS):
    return 1 - (1 - chance) ** rounds


def drawn(k, rules, silent, many):
    """The chance that k of the `silent` rules are among `many` drawn."""
    return comb(silent, k) * comb(rules - silent, many - k) / comb(rules, many)


def spread(data):
    """Share and spread of a beta-binomial that fits best."""
    def chance(k, n, a, b):
        return (lgamma(n + 1) - lgamma(k + 1) - lgamma(n - k + 1) + lgamma(k + a) + lgamma(n - k + b)
                - lgamma(n + a + b) + lgamma(a + b) - lgamma(a) - lgamma(b))
    return max((sum(chance(k, n, m * s, (1 - m) * s) for k, n in data), m, s)
               for m in (i / 200 for i in range(80, 199)) for s in (0.5 * 1.05 ** j for j in range(90)))[1:]


def one_hand(k, n, p, alike):
    """The chance that k of n mistakes that one person made are passed over,
    when they stand and fall together so far (a beta-binomial)."""
    if not alike:
        return comb(n, k) * p ** k * (1 - p) ** (n - k)
    strength = 1 / alike - 1
    a, b = p * strength, (1 - p) * strength
    return exp(lgamma(n + 1) - lgamma(k + 1) - lgamma(n - k + 1) + lgamma(k + a) + lgamma(n - k + b)
               - lgamma(n + a + b) + lgamma(a + b) - lgamma(a) - lgamma(b))


def together(those):
    """The chances of each sum of several counts."""
    out = [1.0]
    for one in those:
        new = [0.0] * (len(out) + len(one) - 1)
        for i, x in enumerate(out):
            for j, y in enumerate(one):
                new[i + j] += x * y
        out = new
    return out


def shown(share, n, causes):
    """The share of answers that a system shows on average when it reached the
    line, for a tool whose true share is this."""
    chances = by_causes(rate_for(share, n), n) if causes else [at_most(k, n, 1 - share) - at_most(k - 1, n, 1 - share) for k in range(n + 1)]
    inside = chances[:without(n) + 1]
    return 1 - sum(k * chance for k, chance in enumerate(inside)) / sum(inside) / n


def still_new(systems):
    """The most that one kind of cause can add to what is new on the next
    system, after so many have been looked at and every cause they showed has
    been mended (theorem 8): the largest p (1 - p) ** systems, which is less
    than 1 / (e * systems)."""
    return (systems / (systems + 1)) ** systems / (systems + 1)


def least_mean(seen, left=0.05):
    """The smallest mean of a count that is still compatible with `seen`."""
    low, high = 0.0, float(seen)
    for _ in range(80):
        middle = (low + high) / 2
        above = 1 - sum(exp(i * log(middle) - middle - lgamma(i + 1)) for i in range(seen))
        low, high = (middle, high) if above < left else (low, middle)
    return low


def both_miss(one, alike):
    """Two judges that overlook a share `one` each, `alike` as their correlation."""
    return one * one + alike * one * (1 - one)


def percent(x):
    return "%.1f %%" % (100 * x) if 0.0995 > x >= 0.0005 or x > 0.9 else "%.0f %%" % (100 * x) if x >= 0.0995 else "< 0.1 %"


def table(title, head, rows):
    print("\n" + title)
    print("| " + " | ".join(head) + " |")
    print("| " + " | ".join("---" for _ in head) + " |")
    for row in rows:
        print("| " + " | ".join(one if isinstance(one, str) else percent(one) for one in row) + " |")


SHARES = (0.80, 0.85, 0.90, 0.95)
MISSED = (0.05, 0.10, 0.20, 0.30)


def tables():
    print("rules that may have no answer: " + ", ".join("%d of %d" % (without(n), n) for n in range(18, 30)))
    table("1a. One system reaches `nine in ten rules have an answer`", ["true share", "rules", "alone", "by causes"],
          [["%.0f %%" % (100 * share), str(n), one_system(share, n, False), one_system(share, n, True)]
           for share in SHARES for n in (18, 23, 29)])
    rows = []
    for share in SHARES:
        alone, causes = (product(one_system(share, n, way) for n in A_ROUND) for way in (False, True))
        rows.append(["%.0f %%" % (100 * share), alone, in_rounds(alone), causes, in_rounds(causes)])
    table("1b. All four of a round do, and one of three rounds does, nothing mended",
          ["true share", "alone: a round", "three", "by causes: a round", "three"], rows)
    other = [size for name, those in TAKEN.items() for size in those if name != "openEuler"] + [7, 4, 1]
    less = [size for those in TAKEN.values() for size in those if size != 19]
    table("   By causes, with the twelve rules of openEuler taken by three causes, and without the one that took 19: one of three rounds",
          ["true share", "three causes", "without the 19"],
          [["%.0f %%" % (100 * share)] + [in_rounds(product(one_system(share, n, True, {size: those.count(size) / len(those) for size in set(those)})
                                                            for n in A_ROUND)) for those in (other, less)] for share in SHARES])
    table("   What the four systems show on average in a round that reached it", ["true share", "alone", "by causes"],
          [["%.0f %%" % (100 * share)] + [sum(shown(share, n, way) for n in A_ROUND) / 4 for way in (False, True)] for share in SHARES])
    share, strength = spread(FIRST_LOOKS.values())
    print("\n(the eight first looks: %d of 8 reach it; a beta-binomial fits with a mean of %.1f %% and a correlation of %.2f)"
          % (sum(seen >= 0.9 * n for seen, n in FIRST_LOOKS.values()), 100 * share, 1 / (strength + 1)))
    table("1c. When a system does everything that is asked with the chance q",
          ["q", "a round", "one of three", "none of three", "all five of experiment 1", "three or four of them", "two or fewer"],
          [["%.0f %%" % (100 * q), q ** 4, in_rounds(q ** 4), 1 - in_rounds(q ** 4), q ** 5,
            at_most(2, 5, 1 - q) - q ** 5, 1 - at_most(2, 5, 1 - q)] for q in (0.3, 0.5, 0.6, 0.7, 0.8, 0.9, 0.95)])
    print("\nafter a round that reached it, another system drawn the same way fails with at most %s; when it is the first of up"
          " to three, with at most %s" % (percent(1 - 0.05 ** (1 / 4)), percent(1 - (1 - 0.95 ** (1 / 3)) ** (1 / 4))))
    print("none of the 7 first looks of which enough is known did everything: at most %s do" % percent(upper(0, 7)))

    table("2a. At most 1 of 12 passed over on each of four systems, against one line for the 48",
          ["true share passed over", "one system", "each of four", "one of three rounds", "at most 3 of 48", "one of three rounds", "at most 1 of 48"],
          [["%.0f %%" % (100 * p), at_most(1, 12, p), at_most(1, 12, p) ** 4, in_rounds(at_most(1, 12, p) ** 4),
            at_most(3, 48, p), in_rounds(at_most(3, 48, p)), at_most(1, 48, p)] for p in MISSED])
    rows = []
    for p in MISSED:
        one = [one_hand(k, 12, p, 0.1) for k in range(13)]
        rows.append(["%.0f %%" % (100 * p), sum(one[:2]) ** 4, sum(together([one] * 4)[:4])])
    table("   The same when the twelve of one person stand and fall together a little (0.1)",
          ["true share passed over", "each of four", "at most 3 of 48"], rows)
    table("2b. What so many of 48 allow to say at 95 %", ["passed over", "at least", "at most"],
          [[str(k), lower(k, 48), upper(k, 48)] for k in range(0, 9)])
    print("\n1 of 12: at most %s" % percent(upper(1, 12)))
    for good, bad in ((0.05, 0.10), (0.05, 0.20)):
        n = next(n for n in range(10, 2000) if any(at_most(c, n, good) >= 0.9 and at_most(c, n, bad) <= 0.1 for c in range(n)))
        c = next(c for c in range(n) if at_most(c, n, good) >= 0.9)
        print("to tell %s from %s, with one chance in ten of being wrong each way: %d mistakes, at most %d passed over"
              % (percent(good), percent(bad), n, c))
    table("2c. Rules without an answer are drawn as well and count as passed over: the chance to keep `at most 1 of 12`",
          ["rules, without an answer", "nothing else passed over", "and 5 % of the others", "and 10 %"],
          [["%d, %d" % (n, silent)] + [sum(drawn(k, n, silent, 12) * at_most(1 - k, 12 - k, p) for k in range(0, min(silent, 1) + 1))
                                       for p in (0.0, 0.05, 0.10)] for n, silent in ((29, 0), (29, 1), (29, 2), (23, 1), (23, 2))])
    print("\nrules that four lots of 12 never draw: %.1f of 29, %.1f of 23" % tuple(n * (1 - 12 / n) ** 4 for n in (29, 23)))
    table("2d. Wrong findings at most one in ten", ["findings", "true share 3 %", "5 %", "10 %", "15 %"],
          [[str(n)] + [at_most(n // 10, n, f) for f in (0.03, 0.05, 0.10, 0.15)] for n in (26, 33, 50, 76)])

    rows = []
    for name, share, silent, wrong, again in (("very good", 0.95, 0.05, 0.04, 0.05), ("fair", 0.90, 0.10, 0.07, 0.15),
                                              ("not good enough", 0.80, 0.20, 0.12, 0.30)):
        answered = [one_system(share, n, True) for n in A_ROUND]
        findings = [at_most(n // 10, n, wrong) for n in (76, 76, 33, 26)]
        others = (1 - again) ** 4 * (1 - again) ** 3
        now = product(answered) * product(findings) * others * at_most(1, 12, silent) ** 4
        then = product(answered) * product(findings) * others * at_most(3, 48, silent)
        rows.append([name, now, in_rounds(now), then, in_rounds(then)])
    table("2e. Every line together (the same kind of fault again, and inside and outside differ, each with 5, 15, 30 % on a system)",
          ["tool", "a round", "one of three", "with one line for the 48", "one of three"], rows)

    table("3a. Of 24 (a round) or 72 mistakes about no rule of ours", ["noticed", "at least", "at most"],
          [["%d of %d" % (k, n), lower(k, n, 0.025), upper(k, n, 0.025)] for k, n in ((6, 24), (12, 24), (18, 24), (36, 72))])
    print("\nthe smallest difference between two searchers that is no accident (two-sided, 5 %):")
    for other in (0, 1, 2, 3, 5, 8):
        ours = next(k for k in range(other, 200) if 2 * at_most(other, other + k, 0.5) <= 0.05)
        print("  %d that only the other one noticed: %d that only we did" % (other, ours))

    table("4. Two judges overlook a tenth each", ["how alike", "both overlook"], [["%.1f" % r, both_miss(0.1, r)] for r in (0, 0.3, 0.6, 1)])
    print("\nsomebody judges again what an agent judged, and disagrees nowhere: of 20 at most %s, of 29 %s, of 59 %s"
          % tuple(percent(upper(0, n)) for n in (20, 29, 59)))

    table("5. Five systems, each on two processors, both have to do", ["one look", "the two alike", "each for itself"],
          [["%.0f %%" % (100 * q), q ** 5, q ** 10] for q in (0.8, 0.9, 0.95)])
    print("\nfive of five: another one fails with at most %s; counted as ten it would be %s, and that is not so"
          % (percent(upper(0, 5)), percent(upper(0, 10))))

    print("\nnew causes on the six first looks that were judged: " + ", ".join("%s %d" % one for one in NEW_CAUSES.items()))
    mean = sum(NEW_CAUSES.values()) / len(NEW_CAUSES)
    table("6. New causes in the third round at most half of those in the first", ["causes on a system, first round -> third", "chance"],
          [["%.1f -> %.1f" % (mean, mean * part), halved(4 * mean, 4 * mean * part)] for part in (1, 0.75, 0.5, 0.25)])

    shown_new, room = sum(NEW_CAUSES.values()), sum(still_new(t) for t in SYSTEMS_BEFORE.values())
    likely, least = shown_new / room, least_mean(shown_new) / room
    print("\n7. Kinds of causes there must be, for %d new ones on six systems looked at after %s others: about %.0f, at least %.0f"
          " at 95 %%; seen up to 0.1.0: %d" % (shown_new, "/".join(str(t) for t in SYSTEMS_BEFORE.values()), likely, least, KINDS_SEEN - KINDS_MADE))
    table("   New ones on the next system, at most, when there are so many kinds", ["systems looked at", "%.0f kinds" % least, "%.0f kinds" % likely],
          [[str(t), "%.1f" % (least * still_new(t)), "%.1f" % (likely * still_new(t))] for t in (13, 18, 30, 50, 100)])

    causes = sum(len(those) for those in TAKEN.values())
    rules = sum(sum(those) for those in TAKEN.values())
    print("\n8. %d causes took %d rules on the eight first looks, %.1f each and %d at most" % (causes, rules, rules / causes, max(max(those) for those in TAKEN.values())))
    table("   A system reaches nine in ten, with as many causes as those had on average (%.1f)" % (causes / len(TAKEN)),
          ["rules", "as it was", "at most three rules each", "one rule each"],
          [[str(n)] + [sum(by_causes(causes / len(TAKEN), n, how)[:without(n) + 1]) for how in (None, capped(3), {1: 1.0})] for n in (23, 29)])

    print("\n9. Two read the same argument and find 15 and 18 faults, 4 of them the same: about %.0f there are, 29 are known"
          % ((15 + 1) * (18 + 1) / (4 + 1) - 1))


def capped(most):
    out = {}
    for size, share in sizes().items():
        out[min(size, most)] = out.get(min(size, most), 0) + share
    return out


def halved(first, third):
    def one(k, mean):
        return exp(k * log(mean) - mean - lgamma(k + 1))
    return sum(one(a, first) * sum(one(b, third) for b in range(0, a // 2 + 1)) for a in range(0, 90))


def check():
    import random
    dice, tries, wrong = random.Random(39), 200000, []

    def same(what, got, wanted, by=0.0006):
        ok = abs(got - wanted) <= by
        print("%s %s: %.4f, %.4f" % ("PASS" if ok else "FAIL", what, got, wanted))
        if not ok:
            wrong.append(what)

    same("59 of 59 (theorem 6)", upper(0, 59), 0.0495)
    same("5 of 5 (theorem 6)", upper(0, 5), 0.4507)
    same("3 wrong of 76 (theorem 6)", at_most(3, 76, 0.1), 0.0480, 0.003)
    same("11 or more of 61 at a tenth (the plan, 5)", 1 - at_most(10, 61, 0.1), 0.038, 0.001)
    same("71 %, five systems at 2 % (the plan, 4)", at_most(3, 76, 0.02) ** 5, 0.71, 0.006)
    same("4 of 4 (0.05 ** (1 / 4))", lower(4, 4), 0.4729)
    same("the chances by causes add up", sum(by_causes(1.3, 29)), 1.0)
    how = sizes()
    for share, n in ((0.8, 29), (0.95, 23)):
        rate, hit = rate_for(share, n), 0
        for _ in range(tries):
            left, gone = exp(-rate), 0
            at = dice.random()
            while at > left:
                at *= dice.random()
                gone += dice.choices(list(how), list(how.values()))[0]
            hit += min(gone, n) <= without(n)
        same("dice, %d rules, %d %%" % (n, 100 * share), hit / tries, one_system(share, n, True), 0.005)
    hit = 0
    for _ in range(tries // 4):
        hit += any(all(sum(dice.random() < 0.1 for _ in range(12)) <= 1 for _ in range(4)) for _ in range(ROUNDS))
    same("dice, 12 on each of four, three rounds", hit / (tries // 4), in_rounds(at_most(1, 12, 0.1) ** 4), 0.01)
    # Theorem 8 on worlds with kinds that are common, rare and mixed.
    for name, kinds in (("rare", [0.02] * 200), ("mixed", [dice.random() ** 3 for _ in range(150)]), ("the worst", [1 / 14] * 150)):
        new, seen = 0, 13
        for _ in range(2000):
            new += sum(dice.random() < p and all(dice.random() >= p for _ in range(seen)) for p in kinds)
        worst = len(kinds) * still_new(seen)
        ok = new / 2000 <= worst * 1.05 and worst < len(kinds) / (exp(1) * seen)
        print("%s kinds that are %s: %.2f new ones after %d systems, at most %.2f" % ("PASS" if ok else "FAIL", name, new / 2000, seen, worst))
        if not ok:
            wrong.append(name)
    print("rounds: %s" % ("ok" if not wrong else "%d differ" % len(wrong)))
    return 1 if wrong else 0


if __name__ == "__main__":
    if sys.argv[1:] == ["check"]:
        sys.exit(check())
    if sys.argv[1:]:
        sys.exit(__doc__)
    tables()
