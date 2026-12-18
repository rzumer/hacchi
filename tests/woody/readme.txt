z80tests.tap is the Z80 test suite of Mark Woodmass (Woody), which tests flags and MEMPTR against the results of an
NEC D780C-1. He published it for emulator authors on the World of Spectrum forums, without stating a license:
https://worldofspectrum.org/forums/discussion/20345/memptr-tests-for-emulator-authors

The file comes from a copy of his site kept by the Internet Archive (SHA-1 329b345610cc94e0af9f8fed60d813b407887aab):
https://web.archive.org/web/2016/http://homepage.ntlworld.com/mark.woodmass/z80tests.tap

48.rom is the ROM of the ZX Spectrum 48K, as distributed with the Fuse emulator (SHA-1
5ea7c2b824672e914525d1d5c419d71b84a426a2). It is not covered by the license of this project.

It is copyright Amstrad, who allow distribution of the ROM but retain the copyright. You may not sell the ROM or embed
it in hardware, although it is allowed to sell a product which contains the ROM, so long as the charge is being made for
the product, not for the ROM itself. See
<http://groups.google.com/group/comp.sys.amstrad.8bit/msg/c092cc4d4943131e> for more details.

It is only used as data by the test suite, which computes checksums over memory, including the ROM.
