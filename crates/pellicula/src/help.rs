//! Headings and examples shown by `-h`.

pub(crate) const KEYS: &str = "Key options";
pub(crate) const ADVANCED: &str = "Advanced options";

pub(crate) const MAIN: &str = "\
Examples:
  pellicula                             ask step by step what to do
  pellicula -i                          open the desktop app
  pellicula encode album album.mp4      make a video, asking for a passphrase
  pellicula verify album.mp4            check that it can still be decoded
  pellicula decode album.mp4 restored   get the files back
  pellicula scatter album E: F: G: -n 2    one locked archive over several places
  pellicula encode -h                   options and examples of one command

Exit status: 0 on success, 1 on failure, 2 when the command line is wrong.";

pub(crate) const DOCTOR: &str = "\
Examples:
  pellicula doctor                      FFmpeg, yt-dlp, Deno and a trial run

It stores a small file in a video, recovers it and deletes both. Nothing is
sent over the network.";

pub(crate) const KEYGEN: &str = "\
Examples:
  pellicula keygen my.key               also writes my.key.pub, safe to share
  pellicula encode album a.mp4 -R my.key.pub
  pellicula decode a.mp4 restored -i my.key

The key is hybrid post-quantum (ML-KEM-768 with X25519): a video collected today
stays closed if a quantum computer is built later. Its public key is about 1950
characters, so give it as a file (-R), not typed. Keys made by older versions
and by the age tool keep working. Only a tool that cannot take the long key needs
--classic, which makes a 62-character X25519 key and gives no such protection.
--qr also writes the public key as a QR code picture (my.key.svg), to print or show on a
screen; it is read by ZXing-based scanners at about 3 pixels per module or more.";

pub(crate) const ENCODE: &str = "\
Examples:
  pellicula encode album album.mp4                asks for a passphrase
  pellicula encode album album.mp4 -R my.key.pub  for the holder of my.key
  pellicula encode album album.mp4 -s safe        slower, survives more damage
  pellicula encode album album.mp4 -m 600 -f      10-hour parts, replace old ones";

pub(crate) const DECODE: &str = "\
Examples:
  pellicula decode album.mp4 restored             asks for the passphrase
  pellicula decode album.mp4 restored -i my.key
  pellicula decode a.001.mp4 a.002.mp4 restored   every part, in order
  pellicula decode album.mp4 one --only album/a.bin   just that file";

pub(crate) const FETCH: &str = "\
Examples:
  pellicula fetch https://youtu.be/... back.mp4
  pellicula verify back.mp4";

pub(crate) const CALIBRATE: &str = "\
Examples:
  pellicula calibrate make probe.mp4    then upload it and download it again
  pellicula calibrate read back.mp4     recommends settings for that host";

pub(crate) const LIST: &str = "\
Examples:
  pellicula list album.mp4
  pellicula list album.mp4 -i my.key";

pub(crate) const VERIFY: &str = "\
Examples:
  pellicula verify back.mp4
  pellicula verify a.001.mp4 a.002.mp4  every part, in order";

pub(crate) const SCATTER: &str = "\
Examples:
  pellicula scatter album E: F: G: -n 2             any two of the three bring it back
  pellicula scatter album A B C D E -n 3 -k         no password: any three places open it
  pellicula scatter album A B C -n 2 -R my.key.pub  for the holder of my.key

A place is a folder: a USB drive, another disk, a folder that a cloud program keeps in
step, a share on another computer. Each gets one file. With -n 2 of 3 places, each file is
half the size of the archive. Take a drive out only after the program has finished.";

pub(crate) const GATHER: &str = "\
Examples:
  pellicula gather E: G: restored                 everything, into a new folder
  pellicula gather E: G: one --only album/a.bin   just that file
  pellicula gather E: G: --list                   what is inside";

pub(crate) const CHECK: &str = "\
Examples:
  pellicula check E: F: G:     reads every byte; no password is needed

Exit status 1 when a share is missing or damaged, even if nothing is lost yet.";

pub(crate) const MEND: &str = "\
Examples:
  pellicula mend E: F: G:      repairs damaged shares where they are
  pellicula mend E: F: H:      H: is new: it gets the share that is missing

No password is needed. The new share is the same as the lost one, byte for byte.";

#[cfg(test)]
mod tests {
    use clap::error::ErrorKind;
    use clap::{CommandFactory, Parser};

    use super::*;
    use crate::Cli;

    #[test]
    fn the_options_do_not_clash() {
        Cli::command().debug_assert();
    }

    #[test]
    fn every_example_is_a_valid_command() {
        let texts = [
            MAIN, KEYGEN, ENCODE, DECODE, FETCH, CALIBRATE, LIST, VERIFY, DOCTOR, SCATTER, GATHER,
            CHECK, MEND,
        ];
        let mut seen = 0;
        for line in texts.iter().flat_map(|text| text.lines()) {
            let Some(line) = line.strip_prefix("  pellicula ") else { continue };
            // Two spaces set the explanation apart from the command.
            let example = line.split("  ").next().unwrap().trim();
            if example.is_empty() {
                continue;
            }
            seen += 1;
            let words = std::iter::once("pellicula").chain(example.split(' '));
            if let Err(error) = Cli::try_parse_from(words) {
                assert_eq!(error.kind(), ErrorKind::DisplayHelp, "{example}: {error}");
            }
        }
        assert_eq!(seen, 35);
    }
}
