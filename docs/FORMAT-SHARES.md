# Shares, version 1

How `pellicula scatter` cuts an archive over several places, in enough detail
to write another reader. [`reference/gather.py`](../reference/gather.py) is
one, written without the program's code; CI compares the two. Integers are big
endian.

An archive is cut into N shares (2 to 32). Any K of them (1 to N - 1) give it
back, whichever they are. Fewer than K show nothing but the size, the day and
the page that every share begins with.

## 1. What is cut

The files are packed as in [format 2, section 5](FORMAT-2.md#5-inside-the-encryption):
a table of names, sizes and SHA-256 sums, then the contents in pieces that are
compressed with LZ4 one by one. The stream name that the table carries is the
first 8 bytes of the archive name below. The whole is encrypted as one
[age v1](https://age-encryption.org/v1) file. Its L bytes are the *locked data*.

There are two ways to lock it:

- with a passphrase or public keys, as for a video. The shares then hold no key.
- with the shares themselves. A hybrid age key (ML-KEM-768 with X25519) is made
  for this one archive, used once and cut as in section 5. Whoever holds K
  shares can open it, and nothing else is needed.

## 2. A share file

`pellicula-<8 hex digits>-<number>of<N>.share`. The name is a help for people;
a reader goes by the header.

```
head      4096 bytes
record 0
record 1
...
head      4096 bytes, the same again
```

The first 3072 bytes of the head are a page of plain ASCII, filled up with
blanks: which share this is, how many are needed, where to get the program, and
this format in 18 lines. A person who finds the file years from now can open it
in a text editor and read what it is. The page is not checked and means nothing
to a reader.

From byte 3072 of the head:

| Bytes | Field |
|---|---|
| 8 | `PLSHARE1` |
| 16 | name of the archive, random |
| 1 | number of this share, from 0 |
| 1 | K, shares needed |
| 1 | N, shares made |
| 1 | 0 |
| 4 | B, block size (this version writes 1,048,576) |
| 8 | L, length of the locked data |
| 8 | seconds since 1970 when it was made |
| 2 | length of the key part, 0 if the shares hold no key |
| | the key part |
| | zeros up to byte 4064 |
| 32 | SHA-256 of bytes 3072 to 4063 |

A head whose sum is wrong is not used; the other copy is. A reader refuses
K = 0, K >= N, N > 32, B outside 4 KiB to 4 MiB, L = 0 or above 2^50, and a key
part above 512 bytes.

## 3. Stretches and records

The locked data is cut into *stretches* of K x B bytes. Each stretch is cut into
K blocks of B bytes. The last stretch is shorter: its blocks are
ceil(rest / K) bytes long, filled up with zeros.

Record s of share i is

| Bytes | Field |
|---|---|
| B, or less in the last record | block i of stretch s |
| 32 x N | SHA-256 of block 0, 1, ... N - 1 of stretch s |
| 32 | seal: SHA-256 of the archive name, s as 8 bytes, and the N sums above |

Every share knows the sums of the blocks in all the others. That is what lets
`check` say which share is damaged and where, without a password, and lets
`mend` write a share again that is lost altogether.

## 4. The blocks

The field is GF(2^8) with the polynomial 0x11D, as in the rest of Pellicula.
Addition is xor.

- Block i for i < K is the data itself, piece i of the stretch.
- Block i for K <= i < N is the sum over j = 0 ... K - 1 of c(i, j) x block j, byte by byte,
  with c(i, j) = (K xor j) / (i xor j).

Any K rows of this matrix can be inverted, so any K blocks of a stretch give the
others. The factor K xor j makes block K the plain xor of all data blocks.

## 5. The key in the shares

Only for archives locked with the shares. The secret is the text of the private
age key, one line in capitals as `age-keygen -pq` writes it, without a line end.
Each of its bytes is the value at 0 of a random polynomial of degree K - 1 over
the same field (Shamir's scheme); share i holds the values at the point i + 1.
From K shares the byte is the usual interpolation at 0. With fewer, every value of
the byte is equally likely; a test counts this for all values.

## 6. Reading

1. Read the head of each file, the first good copy.
2. Take the shares with one archive name and with the same K, N, B, L and length
   of the key part.
3. For each stretch, take the lists of sums whose seal is right. If they are not all the
   same, use the one that most shares carry, if those are at least K; without one, the
   stretch is lost. A block counts only if its SHA-256 is the one in the list.
4. K good blocks give the stretch. If there are fewer, the stretch is lost: files that
   do not touch it still come back, and those that do are named.
5. Open the age file. Every file is compared with the SHA-256 in the table.

The seal and the sums find damage, not a clever forger: they are not keyed.
Protection against changed data comes from age, whose authentication covers every
byte, and from the sums inside it. A share that lies costs time and can be the
reason that a stretch is lost; it cannot make a wrong file. With K = 1 two shares that
contradict each other cannot be told apart by counting: opening may fail until the
changed one is left out.

## 7. Size

A share is about 1/K of the compressed files. The records add 32 x (N + 1) bytes for
each block, 192 bytes in a megabyte for N = 5, and the two heads add 8 KiB.
