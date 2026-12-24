# Newton motion, part 1: the cradle and springy branches

Built and measured on 2026-12-24 on the owner's PC, in a release build.
Spec: [newton-motion](../specs/newton-motion.md). How it feels and sounds is for the owner to judge.

## Newton's cradle

After a commit or a push, a steel ball swings in and hits the branch. The hit runs along up to
five commits, and the last one swings out and clicks back twice. It takes 0.87 seconds.

![The ball comes in](newton-motion/ball_comes.png)
![The last commit swings out](newton-motion/swing.png)

If a push is refused or fails, the branch doesn't move and the ball bounces off:

![Refused](newton-motion/refused.png)

- It waits until Git is done and the tree shows the result. A cancelled push plays nothing.
- If the commit is just out of sight, for example behind the Changes panel, the view moves to it.
  If you are looking at another part of the history, nothing plays and the view stays.
- If an open panel covers the whole tree, you only hear the clicks.

## Springy branches

Drag a commit and its branch stretches. Up to eight neighbours on each side follow. Let go, and it
wobbles back.

![Pulled](newton-motion/pulled.png)
![Just let go](newton-motion/let_go.png)

Dragging a line or the ground still moves the view, and a click still opens the commit.

Known limit: if older commits finish loading while you hold a commit, it jumps back and you have to
take hold of it again. This only happens near the oldest loaded commit of a long history.

## Sound

A soft click with each hit, worked out by the app itself. The speaker button at the end of the
toolbar turns it off. The choice is kept in `sound.txt`, beside the list of recent repos.

## Reduced motion

With Windows' animations off nothing swings, stretches or clicks, and dragging a commit moves the
view as it did before.

## Measured

The scene plays the cradle, then pulls a commit and lets go, for nine seconds.

| Scene | Frames per second | Graphics chip per frame: usual, longest | Frames later than 25 ms |
|---|---|---|---|
| 26 commits | 60.0 | 0.5 ms, 0.7 ms | 0 of 541 |
| 5,000 commits, maximized | 60.0 | 0.8 ms, 1.3 ms | 1 of 541 |

```powershell
cargo build --release -p gitnewton --bins
```

```powershell
target\release\gitnewton.exe --bench newton --commits 5000 --maximized --seconds 9 --report bench.txt
```
