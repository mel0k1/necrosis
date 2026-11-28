/* Thin type shim between Plan 9's libsec and this crate's no_std world.
   The algorithm in sha1block.c is vendored verbatim; only these typedefs
   are ours, mirroring Plan 9's port/lib.h integer types on LP64. */
typedef unsigned char uchar;
typedef unsigned int u32int;
typedef unsigned long ulong;
