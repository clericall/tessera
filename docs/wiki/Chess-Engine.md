# Chess engine

The [engine entry point](https://github.com/clericall/tessera/blob/main/engine/bb.ter) is `engine/bb.ter`.
It speaks the Universal Chess Interface (UCI) over standard input and output.
After [installing `tesserac`](Getting-Started.md), start it
from the repository root.

```sh
tesserac run engine/bb.ter --native
```

For a chess GUI, build a persistent executable with `tesserac build engine/bb.ter -o tessera-engine`
and select that file in the GUI. Use `-o tessera-engine.exe` on Windows.

## Ask for a move

Enter one command per line. Wait for `uciok` after `uci` and `readyok` after `isready`.

```text
uci
isready
position startpos moves e2e4 e7e5
go depth 4
```

The engine reports `info` lines as it searches, then `bestmove` in coordinate notation.
Use `go movetime 1000` for a time budget in milliseconds or `go nodes 30000` for a node
budget. The search checks limits periodically. It reads the next command after the search
returns. Send `quit` to exit.

`ucinewgame` resets the board and clears the transposition table. The engine accepts
`Threads` and `Hash` for GUI compatibility. It always uses one thread and a table of
262,144 entries.

## Check move generation

Enter `perft 3` at the engine prompt. This counts legal move sequences three plies deep
from each of six built-in positions. The suite uses the same positions after any `position` command.

```text
perft depth 3
start   8902
kiwi    97862
pos3    2812
pos4    9467
pos5    62379
pos6    89890
```

For search speed, start a fresh process and enter `bench 6`. It reports nodes, elapsed
milliseconds and nodes per second. Compare runs at the same depth and CPU tier.
The [historical results](https://github.com/clericall/tessera/tree/main/docs/results) record earlier builds.

## Try a neural evaluation

The engine starts with a hand-written evaluation. To train an optional network, supply
a PGN file named `games.pgn` with several completed games and at least 64 usable positions.
The converter skips the first eight plies of each game. Run these commands in a shell
from the repository root with Python 3.9 or newer and the `python-chess` and `numpy` packages installed.

```sh
python tools/gen_data.py --pgn games.pgn --out training.bin
python tools/train.py --data training.bin --out model.tnn --hidden 32
```

Start the engine from the same directory. Load the weights **before** setting the position
so the engine initializes both accumulators with the new weights.

```text
setoption name EvalFile value model.tnn
position startpos moves e2e4 e7e5
eval
```

Look for `info string nnue loaded`. The `eval` command reports `accok=yes` when the
incremental accumulators match a fresh calculation. Use `setoption name UseNNUE value false` to
return to the hand-written evaluation.

## Source map

In [`engine/modules/`](https://github.com/clericall/tessera/tree/main/engine/modules),
`types.ter` defines `Pos`. `movegen.ter` parses FEN, builds attack tables at startup and
returns a new position for each move. `search.ter` runs iterative deepening with alpha-beta
and quiescence search. `eval.ter` and `nnue.ter` score positions. `uci.ter` handles the
protocol and holds the six test positions.

See [Compiler](Compiler.md) for native build options
and [Troubleshooting](Troubleshooting.md) for startup and file errors.
