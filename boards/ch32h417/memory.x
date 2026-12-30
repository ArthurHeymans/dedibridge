/*
 * CH32H417QEU6, V3F boot core only. The V5F is never started, so this image
 * may use flash past the 64 KiB slot dual-core layouts give the V3F.
 *
 * Code flash is far slower than the core and the V3F has no usable cache, so
 * link.x copies the whole program into the zero-wait shared SRAM.
 */
MEMORY
{
    CODE  (rx)  : ORIGIN = 0x00000000, LENGTH = 256K
    RAM   (rwx) : ORIGIN = 0x20100000, LENGTH = 448K
    STACK (rwx) : ORIGIN = 0x20170000, LENGTH = 32K
}

REGION_ALIAS("FLASH", CODE);
REGION_ALIAS("REGION_TEXT", CODE);
REGION_ALIAS("REGION_RODATA", CODE);
REGION_ALIAS("REGION_DATA", RAM);
REGION_ALIAS("REGION_BSS", RAM);
REGION_ALIAS("REGION_HEAP", RAM);
REGION_ALIAS("REGION_STACK", STACK);
