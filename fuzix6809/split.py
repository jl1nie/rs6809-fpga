#!/usr/bin/env python3
"""split.py UCP-SCRIPT SYSTEM GAMES: what build-filesystem gives to ucp for
one disk, as two: /usr/games is a disk of its own, mounted there."""
import sys

GAMES = '/usr/games'
system, games, cwd = [], [], '/'
for line in open(sys.argv[1]).read().splitlines():
    word = line.split()
    if word and word[0] == 'cd':
        cwd = word[1]
        if cwd == GAMES or cwd.startswith(GAMES + '/'):
            games.append('cd ' + (cwd[len(GAMES):] or '/'))
        else:
            system.append(line)
    elif cwd == GAMES or cwd.startswith(GAMES + '/'):
        assert word[0] in ('mkdir', 'chmod', 'bget'), line
        games.append(line)
    else:
        assert GAMES + '/' not in line, line
        system.append(line)
open(sys.argv[2], 'w').write('\n'.join(system) + '\n')
open(sys.argv[3], 'w').write('\n'.join(games + ['exit']) + '\n')
