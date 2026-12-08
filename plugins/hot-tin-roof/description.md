# Hot Tin Roof

A drum machine that can't keep still. Four lanes (kick, snare, metal and blip) each
loop at their own length, so the pattern keeps landing in new places against the bar.
Snares and metal roll in tight, speeding-up bursts, and no two metal hits sound
quite the same. Press play and it drums by itself: hard, metallic, restless beats
for drill'n'bass, breakcore, glitchy IDM, or a broken groove under a slower track.

## How it works

- **Four lanes, four loops.** Each lane has its own **Steps** (up to 32), **Rate**
  (1/8 to 1/32, triplets too) and **Hits**. Hot Tin Roof spreads the hits as evenly
  as it can, and **Rotate** turns the pattern. A kick on 16 steps, a snare on 12 and
  a bell on 7 only line up again after many bars.
- **Drawn steps.** Switch a lane from **Euclid** to **Drawn**, open the **Steps**
  tab, and paint your own pattern: rest, hit or accent. **Steps** sets how many of
  them play.
- **Rolls.** **Roll Chance** sets how often a hit turns into a roll that leads into
  it. Then choose how many hits the roll has (**Repeats**), how fast they come
  (**Rate**, in milliseconds, or in note values with **Sync**) and whether the roll
  speeds up or slows down (**Curve**). **Pitch** bends the roll into its final
  hit, and **Decay** makes the hits before it shorter. A roll always ends exactly
  on its step.
- **Always changing, never random.** **Mutate** drops hits and adds ghost notes,
  differently in every bar. **Chance** thins a lane out. **Seed** picks another
  set of choices. It's all worked out from the song position, so the same bar
  always plays the same way: render it twice, loop it or jump around, and nothing
  changes.
- **Lock** freezes the bar that's playing and repeats it until you switch Lock
  off. It's saved with your project.
- **Groove.** **Swing** delays every second step. **Push** moves a whole lane
  earlier or later, by up to 25 ms.
- **The sounds.** A punchy kick, a snappy snare, a struck piece of metal (a
  **Material**: bell, triangle, splash or tube) and a blip that goes from a soft
  sine to a buzzy square. **Vary** makes every metal hit a slightly different
  strike of the same object, the way a real one never rings the same twice.
- **Shape** is one envelope over every hit, for tighter or longer drums.

The rings on the left show each lane as it plays: its steps as dots, the step
that's playing, and a spark on every step that will roll.

## Your keyboard

- **C1, D1, F#1, A#1** while the song plays: hold one for a **fill**. That lane
  plays and rolls on every step until you let go. With the song stopped, the same
  keys play the lane's sound once.
- **C2, D2, F#2, A#2**: hold one to **mute** its lane.

## Try first

- Load **Brittle Drill** and turn **Mutate** up and down: the same groove goes from
  steady to unhinged.
- On the **Metal** lane, set **Vary** to 0, then to 100 %, and listen to the hits
  come alive.
- Hold **D1** for a bar before a drop: the snare rolls straight into it.
- Found a bar you love? Press **Lock**.
