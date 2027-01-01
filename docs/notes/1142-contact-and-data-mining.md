# §1142. The creator's phone and address, and data mining (2026-12-30)

An export left out the creator's phone and postal address and
`plus:DataMining`, which an XMP beside the frame can carry (issue 1182).
The credit kept the e-mail and the website alone (§1096). It now keeps
these too, and an export writes them.

**The fields.** In the credit, so in its one field of the join:
`CiTelWork`, `CiAdrExtadr`, `CiAdrCity`, `CiAdrRegion`, `CiAdrPcode`, and
`CiAdrCtry` of `Iptc4xmpCore:CreatorContactInfo`, and `plus:DataMining`.
The whole address is kept, not only the street and the city, since half
an address is another address. The contact's city is not the frame's
(`photoshop:City`).

**Data mining is kept as text.** Its value is a URL from PLUS's
vocabulary, such as `http://ns.useplus.org/ldf/vocab/DMI-PROHIBITED`.
greycard does not check it against a list, so a value it does not know
still reaches the export. It is read from an attribute, an element, or
RDF's `rdf:resource`. A new one is written as an element with text, and
an attribute stays one. A form that is none of these is not read, and a
write leaves it in the file unless the frame has a value of its own.

**A file level.** A build that knows the credit without these would drop
them on its next save, so a file that holds one is written at
`levels::CONTACT_LEVEL`. A credit without them stays at its own level.

**An XMP read before.** A build since §1096 took the credit and left
these in the file as another program's. Now that they are greycard's, a
frame it read would say none, and the next write would take them out of
the file. So the mark says whether they were read (`Adopted::contact`).
Where it does not, each is taken once where the frame says none, and a
write under such a mark leaves the file's alone. That holds for a credit
read and then cleared too: that build never showed these, so nobody
cleared them, and a prohibition is not dropped unasked. A credit cleared
under a mark from before any of it was read stays clear.

**Room in a JPEG.** The terms and the contact share one limit in the
packet, `TERMS_BYTES`. It goes from 3,000 bytes to 2,500: with every field
at its most, the new elements took the packet 356 bytes past a JPEG's
segment. The data mining is placed first and the usage terms last. An
address that does not fit is left out whole, and then takes no room from
the terms.

**Not done.**
- The window does not show these fields: METADATA's IPTC view needs its
  words agreed first. A new name typed there over the creator leaves the
  old phone and address in the credit.
- `plus:OtherConstraints`, which the data mining value
  `DMI-PROHIBITED-SEECONSTRAINT` refers to, is not carried.
- The headline, the credit line, the source, the job title, and the
  instructions (issue 106).
