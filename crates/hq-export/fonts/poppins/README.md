# Poppins, a Latin subset

Regular, Italic, Bold and Bold Italic, about 24 KB each. Built into the PDF writer so a brand kit
that asks for Poppins gets it on every machine, a phone included.

- Source: the Poppins Project (https://github.com/itfoundry/Poppins), SIL Open Font License 1.1,
  `OFL.txt`. No reserved font name.
- Made with fontTools: `pyftsubset Poppins-Regular.ttf --unicodes=<Latin, Latin Extended-A,
  punctuation, currency signs> --layout-features='*' --output-file=...`. A letter outside the
  subset falls back to the next font in the list.
