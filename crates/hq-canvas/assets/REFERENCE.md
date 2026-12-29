# Canvas markup

You write what is on the canvas, never where it goes. The engine sizes and places everything,
draws it, and lists what looks wrong. It is XML: close every tag, quote every value. Common
HTML and CSS spellings (`<div>`, `<h1>`, `<ul>`, `padding`, `style="color: red"`, a table with
`<td>`, a chart with `<bar label value>`) are read as the parts below. What has no place is listed
as `left_out`, so write the names below when you know them.

A canvas is an unlimited plane of boards. A board is one screen, page, poster or diagram.
`<mindmap>`, `<flow>`, `<chart>`, `<table>`, `<timeline>` and `<sequence>` can also stand on their
own, or sit on a board.

```
<canvas theme="light" accent="#0f766e">
  <board name="Home" size="phone">
    <nav title="Shop" action="search"/>
    <col pad="16" gap="12" grow="1">
      <stat label="Sales today" value="UGX 420,000" delta="+12% on last week"/>
      <item title="Sugar" subtitle="4 kg left" trailing="UGX 4,500" icon="package" chevron/>
      <button>New sale</button>
    </col>
    <tabbar>
      <tab label="Home" icon="home" active/>
      <tab label="Stock" icon="package"/>
    </tabbar>
  </board>
</canvas>
```

## One product, one look

`<canvas brand="name">` (or on one board) draws in that brand: its colours, corner radius and,
with `<image src="brand:logo"/>`, its logo. `help` lists the brands there are. Use it for every
screen of the same product, and name colours (accent, surface, muted) rather than hex.

## Boards

`<board name size theme accent direction="row" pad gap align justify bg x y w h>`

`size`: phone (390x844, the default), small-phone (360x780), tablet (820x1180),
desktop (1440x900), slide (960x540), square (540x540), portrait (540x675), story (540x960),
a4 (794x1123), auto (as large as its content), or `WIDTHxHEIGHT`. `h="hug"` fits the height to
the content (a long page). A board with `<nav>` or `<tabbar>` has no padding, so put the body in
`<col pad="16" gap="12" grow="1">`. Boards are laid out in rows; `x` and `y` place one by hand.
A board that holds only a mind map or flowchart (and a heading) takes the diagram's size, unless it
is a slide, square, portrait, story, a4 or `WIDTHxHEIGHT`, where the diagram is scaled to fit.

## Layout

- `<col>` stacks, `<row>` sits side by side (`wrap` to fold), `<grid cols="3">` makes columns.
- `<card>` a padded surface with a border. `<box>` a plain column.
- `<stack>` places children freely by `x` and `y`. `<circle size="80">`, `<divider/>`,
  `<spacer/>` (pushes what follows to the far end).

Every element takes: `id`, `w`, `h` (a number, `50%`, `fill` or `hug`), `grow="1"`, `pad`
(`16`, `12 20`, or top right bottom left), `gap`, `align` (start, center, end, stretch),
`justify` (start, center, end, between, around, evenly), `bg`, `border`, `color`, `radius`,
`shadow` (sm, md, lg), `opacity`.

Colours: accent, on-accent, text, muted, surface, border, bg, success, warning, danger, info,
white, black, none, or a hex. Prefer the names: they follow the theme and stay readable.

## Words

`<text style="title">Words</text>`. Styles: display, title, heading, subtitle, body (default),
label, caption. Also `size`, `weight` (400, 500, 600, 700), `text-align`, `lines` (cut after).
Write `\n` for a new line.

## Parts

- `<button variant icon tone size="sm|md|lg">Label</button>`. Variants: primary, secondary,
  outline, ghost, danger.
- `<input label placeholder value icon type="password" multiline/>`
- `<checkbox label checked/>`, `<radio label checked/>`, `<toggle label on/>`
- `<chip label selected icon/>`, `<badge label tone/>`, `<avatar name src size/>`
- `<nav title back action="ICON"/>`, `<tabbar><tab label icon active/></tabbar>`
- `<item title subtitle icon avatar="Name" trailing chevron/>` a list row
- `<progress value="0-100" tone/>`, `<stat label value delta tone/>`
- `<note tone="yellow|green|blue|pink|purple|orange">Sticky note</note>`
- `<icon name="check" size="20" color="accent"/>`
- `<image src="vault/path.png" alt="what it shows" fit="cover|contain" w h radius/>`. A picture
  that is missing draws as a placeholder labelled with `alt`.

## Mind maps

```
<mindmap name="Launch" direction="right">
  <node text="Launch">
    <node text="People"><node text="Hire a driver"/></node>
    <node text="Money" tone="warning"><node text="Float"/></node>
  </node>
</mindmap>
```

One root node, nested as deep as you like. Branches fan out on both sides unless
`direction="right"`. A branch takes its parent's colour unless it has a `tone`.

A map too wide to read on a phone is drawn as cards, one per branch, except on a slide.
`layout="map"` keeps the branches.

## Flowcharts

```
<flow name="Order" direction="down">
  <step id="a" shape="start">Order comes in</step>
  <step id="b" shape="decision">In stock?</step>
  <step id="c">Pack it</step>
  <step id="d">Order from supplier</step>
  <link from="a" to="b"/>
  <link from="b" to="c" label="yes"/>
  <link from="b" to="d" label="no"/>
  <link from="d" to="b" dashed/>
</flow>
```

With no `<link>` at all, steps are joined in the order written. `direction`: down (default) or right. `shape`: box (default), start or end (pill), decision
(diamond), card. Give every step an `id` for the links. A flow written across that would be too
wide for a phone runs downward, except on a slide or with `layout="map"`.

## Charts, tables, timelines, sequences

```
<canvas>
  <chart type="bar" title="Money in and out" unit="UGX" labels="Oct, Nov, Dec">
    <series name="In" values="1,200,000 1,450,000 980,000" tone="success"/>
    <series name="Out" values="900,000 1,100,000 1,050,000" tone="warning"/>
  </chart>
  <table title="Where should the relay run?" columns="Option | Monthly cost | Phone off">
    <tr>Phone only | UGX 0 | Nothing arrives</tr>
    <tr tone="success">Small server | UGX 22,000 | Messages wait</tr>
  </table>
  <timeline title="Release">
    <event when="Mon" title="Build" state="done">All checks passed</event>
    <event when="Tue" title="Phone test" state="now"/>
    <event when="Thu" title="Ship" state="next"/>
  </timeline>
  <sequence title="Approving a command">
    <actor id="mac" label="Mac"/>
    <actor id="phone" label="Phone"/>
    <message from="mac" to="phone">Asks to run a command</message>
    <message from="phone" to="phone">Checks the rules</message>
    <message from="phone" to="mac" dashed>Allowed</message>
  </sequence>
</canvas>
```

- `<chart type labels title unit direction>`: bar (default), line or donut. One `<series name
  values tone>` per set of numbers, one number per label; a donut draws one. Separate labels with
  `,` (or `|` if a label holds a comma) and numbers with spaces. Bars lie down by themselves when
  the labels are long; `direction="right"` or `"down"` decides it.
- `<table title columns="A | B">` holds `<tr tone>cell | cell</tr>`. Figures line up on the right;
  a `tone` marks the row that matters.
- `<timeline title direction>` holds `<event when title state tone>detail</event>`. `state`: done,
  now, next. Down the page unless `direction="right"` (for a few short steps).
- `<sequence title>` holds `<actor id label>` and `<message from to dashed>words</message>`, in
  order. With no `<actor>`, the names in `from` and `to` are the actors. `dashed` is for replies; `from` equal to `to` is a step one actor takes alone.

## Working well

- Start from the problem: who is looking at this screen and what must they do first.
- One primary button per screen. Group with space before lines and boxes.
- Use real words and numbers, not lorem ipsum, so the layout is tested by what it will hold.
- Read the findings and look at the picture. Fix by id with edit, do not redraw the whole board.

## 3D models

`<model name units>` is one object, built from `<part>`s. Give real sizes. Never give positions:
say which face of which part each one sits against. A part nested in a part is attached to it,
and the first part stands on the floor. It draws from four sides with the overall size. `x` is to
the right, `y` is up, `z` comes towards the viewer. `units` is only the word written (mm).

```
<model name="Side table">
  <part id="top" w="600" h="30" d="400" round="8" color="#a06b3b">
    <part id="leg" w="40" h="500" d="40" side="bottom" align="left front" inset="25" mirror="xz"/>
    <part id="shelf" w="500" h="18" d="300" side="bottom" gap="300"/>
    <part id="bowl" shape="lathe" points="0,0 40,0 90,60 84,60 36,8 0,8" side="top" finish="gloss"/>
  </part>
</model>
```

Shapes (`shape`, default box): `box w h d`; `cylinder dia h`; `cone dia h` (`top` for a flat
top); `tube dia h wall`; `sphere dia`; `torus dia tube` (lies flat); `lathe points` (pairs of
radius,height turned around the upright axis: cups, bowls, knobs, bottles); `extrude points d`
(a flat outline in x,y pushed `d` deep: brackets, letters, gables); `pipe points dia` (a round rod
along points x,y or x,y,z, corners bent to `bend`: handles, bent legs, rails, hooks; repeat the
first point to close it; the points give the rod's own shape, placed like any part).
`holes="x,y,dia x,y,w,h"` cuts round or square-cornered holes (windows, slots), through
an extrude,
or through a box from the front (from above on a flat board such as a shelf), measured from
its middle (x then y, or x then front on a flat board). A square-cornered one that reaches a top or
bottom edge is cut out of it, as a door at the foot of a wall; others leave some edge round them.
A gable roof is an extrude with a triangle outline, `d` as long as the
house, on `top`.

The first part takes no placing or copying. Further parts written beside it attach to it.

Placing, against the part it is nested in: `side` = top (default), bottom, left, right, front,
back or center. `align` = faces to line up (`"left front"`), with `inset` in from them. `gap`
away from the face (negative sinks in). `align="floor"` stands a part and what is on it on the
floor, as a stool beside a table. `on="seat"` attaches a part to any part
written before it, named with `id="seat"`, not the one it is written in. `offset="x y z"` is a last nudge. `turn="x y z"` turns
the part itself, in degrees. `color` is a hex. `round="r"` rounds the edges of a box or the rims
of a cylinder; use a little on anything a hand touches. `finish="gloss"` (paint, glaze, plastic)
or `"metal"` shines; the default is matte.

Copies, each carrying what is nested in it: `mirror="x"`, `"z"` or `"xz"` reflects to the other
side; `repeat="4" axis="y"` spaces them evenly; `ring="6"` sets them round the upright axis, or
round `axis="x"` or `"z"` for spokes and clock marks (move the first one off centre with `align` or
`side`).

Export the object as a file with canvas action `export`: `format="stl"` for 3D printing
(millimetres, z up, no colour) or `"glb"` for 3D viewers and editors (parts named, with colours).
