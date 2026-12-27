# Canvas markup

You write what is on the canvas, never where it goes. The engine sizes and places everything,
draws it, and lists what looks wrong. It is XML: close every tag, quote every value.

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

`direction`: down (default) or right. `shape`: box (default), start or end (pill), decision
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
  order. `dashed` is for replies; `from` equal to `to` is a step one actor takes alone.

## Working well

- Start from the problem: who is looking at this screen and what must they do first.
- One primary button per screen. Group with space before lines and boxes.
- Use real words and numbers, not lorem ipsum, so the layout is tested by what it will hold.
- Read the findings and look at the picture. Fix by id with edit, do not redraw the whole board.
