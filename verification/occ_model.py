"""Finite-state reference model of two overlapping OCC writers.

Enumerates begin/read/write/commit interleavings, including absent keys,
and asserts every accepted observed history matches commit-order serial
execution. This checks the abstract protocol, not compiled Rust.
"""
from itertools import product
from collections import deque

def check():
    examined = 0
    for reads in product(range(2), repeat=2):
        for writes in product(range(2), repeat=2):
            # State: values, last-write generations, generation, transaction
            # phase/base/read observation, and accepted serial execution log.
            start = ((0,0), (0,0), 0, ((0,0,0),(0,0,0)), ())
            pending = deque([start])
            seen = set()
            while pending:
                values, versions, generation, txs, log = state = pending.popleft()
                if state in seen:
                    continue
                seen.add(state)
                examined += 1
                for i,(phase,base,observed) in enumerate(txs):
                    if phase == 3:
                        continue
                    new = list(txs)
                    if phase == 0:
                        # Capture a coherent snapshot at begin; the one read
                        # is represented by its value at the pinned generation.
                        new[i] = (1,generation,values[reads[i]])
                        pending.append((values,versions,generation,tuple(new),log))
                    elif phase == 1:
                        new[i] = (2,base,observed)
                        pending.append((values,versions,generation,tuple(new),log))
                    else:
                        new[i] = (3,base,observed)
                        if max(versions[reads[i]],versions[writes[i]]) > base:
                            pending.append((values,versions,generation,tuple(new),log))
                            continue
                        serial = [0,0]
                        for prior in log:
                            serial[writes[prior]] = prior+1
                        assert serial[reads[i]] == observed
                        assert tuple(serial) == values
                        serial[writes[i]] = i+1
                        updated = list(versions)
                        updated[writes[i]] = generation+1
                        pending.append((tuple(serial),tuple(updated),generation+1,tuple(new),log+(i,)))
    print(f"OCC abstract model: {examined} states checked, serial witness invariant holds")

if __name__ == "__main__":
    check()
