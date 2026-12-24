# Newton motion: spec

Status: confirmed by the owner on 2026-12-24. Progress is in `TASKS.md`.

## Purpose

The name gitnewton should show in how the branches move: fun, but also useful. A hit that goes
through means it worked; a bounce back means it was refused.

Four effects, in two parts. After part 1, stop so the owner can try it before part 2 starts.

## Part 1

**Newton's cradle**

- Commit: a ball hits the branch, the hit runs along it, and the new commit swings out at the
  end and clicks back two or three times, smaller each time.
- Push that worked: the last commit swings out and clicks back.
- Push refused or failed: the ball bounces back. The error shows as it did before.
- The swing is about one commit's width and takes under 1 second.
- It plays only after Git has finished.

**Springy branches**

- Dragging a commit pulls it along with the mouse, harder the further it goes, up to a limit.
- Its neighbours on the branch follow, less with distance. Lines joining other branches
  stretch, but those branches stay put.
- Let go, and it wobbles back in about 1 second.
- Dragging a line or empty space still moves the view. A click still opens the commit.

**Sound**

- A soft click on cradle hits, on by default. Our own sound, no new library.
- A speaker button in the toolbar turns it off, and the choice is remembered.

## Part 2

- **Falling apple:** a branch that was deleted snaps off, falls, bounces once and drops out of
  the window.
- **Throw the tree:** after a drag the view slides on, slows down, and bounces softly at either
  end of the history.

## Rules

- Never delay Git or block a click.
- Commits always end exactly in their place. The tree layout itself is never changed.
- With Windows' animations turned off: no motion and no click sound.
- Nothing is drawn once everything is still.

## Done means

For part 1, see the [report](../docs/newton-motion.md):

- [x] 60 fps during both effects, also with 5,000 commits
- [x] Tests: everything comes to rest in its exact place, a refused push bounces back, and
      reduced motion stays still
- [x] Existing tests pass
- [x] Pictures of the effects in a report
- [ ] The owner has tried it

## Not touched

Git commands, the tree layout, colours and sizes.

## Priorities

Safety, then speed, then looks. Saved as local commits; nothing is pushed.
