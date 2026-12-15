# Fonts

Keep font files and their redistribution licenses in this directory. Name each
license `<family>-LICENSE.txt` using letters, digits, underscores, dots or hyphens.
Include all license notices required by each distributed font family.

Import the font files from `ui/editor.slint` and set their family names in
`ui/theme.slint`. When replacing a family, remove its unused fonts and license.
Linux and Windows staging automatically copy every `*-LICENSE.txt` here into the
package's font-license directory. No packaging script needs the family names.

Packaging requires at least one font license. It checks file integrity but cannot
determine whether a license legally covers a particular font; keep that pairing
correct when changing assets.
