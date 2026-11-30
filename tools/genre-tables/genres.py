"""The 26 Final Cat Pro genres and where their tracks come from.

The order is the plugin's Genre param order (choice i is GENRES[i]). Each genre maps
to FMA genre ids (fma_metadata/genres.csv) and to lower-case genre tags of a local collection. A track
belongs to a genre if any of its FMA genres (the track's own `genres`, not the
inherited `genres_all`) or its local tag is listed. Where FMA has no such genre, the
nearest one is used and NOTES says so; where neither source has one, the genre is
left empty rather than borrowed from a neighbour, and the plugin falls back to the
pooled "Other" table (see build.py).
"""

GENRES = [
    "Acoustic", "Ambient", "Bass Music", "Chiptune", "Downtempo", "Drum & Bass", "EDM",
    "Electro", "Experimental", "Funk", "Future Bass", "Hardcore", "Hip Hop", "House",
    "Indie", "Industrial", "Lo-Fi", "Other", "Pop", "Reggae", "Rock", "Soundtrack",
    "Synthwave", "Techno", "Trance", "Trap",
]

# FMA genre ids (genres.csv). Names in comments.
FMA = {
    "Acoustic": [103, 137, 63, 180],  # Singer-Songwriter, Americana, Bluegrass, British Folk
    "Ambient": [107, 42],  # Ambient, Ambient Electronic
    "Bass Music": [468, 491, 693],  # Dubstep, Skweee, Wonky
    "Chiptune": [240, 297],  # Chiptune, Chip Music
    "Downtempo": [495, 286, 400],  # Downtempo, Trip-Hop, Chill-out
    "Drum & Bass": [337, 695],  # Drum & Bass, Jungle
    "EDM": [296],  # Dance
    "Electro": [64],  # Electro-Punk
    "Experimental": [38, 1, 32, 41],  # Experimental, Avant-Garde, Noise, Electroacoustic
    "Funk": [19, 11],  # Funk, Disco
    "Future Bass": [],
    "Hardcore": [185],  # Breakcore - Hard
    "Hip Hop": [21, 539, 100, 580],  # Hip-Hop, Rap, Alternative Hip-Hop, Abstract Hip-Hop
    "House": [182],  # House
    "Indie": [66],  # Indie-Rock
    "Industrial": [70],  # Industrial
    "Lo-Fi": [811],  # Hip-Hop Beats
    "Other": [],  # pooled from all others, see build.py
    "Pop": [10],  # Pop
    "Reggae": [79, 602],  # Reggae - Dub, Reggae - Dancehall
    "Rock": [12, 45, 85],  # Rock, Loud-Rock, Garage
    "Soundtrack": [18],  # Soundtrack
    "Synthwave": [362, 88],  # Synth Pop, New Wave
    "Techno": [181, 184],  # Techno, Minimal Electronic
    "Trance": [],
    "Trap": [],
}

# Lower-case, stripped genre tags of the local collection.
LOCAL = {
    "Acoustic": ["folk", "singer/songwriter", "psych-folk"],
    "Ambient": ["ambient"],
    "Bass Music": ["dubstep", "dubstep/grime", "chillstep", "bass"],
    "Chiptune": ["chiptune", "chipbreak", "chiptek", "dubstep / 8bit"],
    "Downtempo": ["downtempo", "trip hop", "trip-hop", "downtempo/nu jazz", "chill out",
                  "beats / downtempo / boogie"],
    "Drum & Bass": ["drum & bass"],
    "EDM": ["eurodance", "electro house"],
    "Electro": ["electro"],
    "Experimental": ["experimental", "idm & experimental", "noise"],
    "Funk": ["disco", "disco / edits / funk", "disco/nu disco/re-edits", "soul"],
    "Future Bass": [],
    "Hardcore": ["hardcore"],
    "Hip Hop": ["rap", "hip-hop", "hip hop / rap", "hip-hop/rap", "hip hop/rap", "hip hop"],
    "House": ["house", "dance & house", "tech house"],
    "Indie": ["indie"],
    "Industrial": [],
    "Lo-Fi": [],
    "Other": [],
    "Pop": ["pop", "top 40"],
    "Reggae": ["reggae"],
    "Rock": ["rock", "grunge", "hard rock", "alternrock", "alternative rock", "classic rock",
             "alt. rock", "punk rock", "punk"],
    "Soundtrack": ["soundtrack", "film soundtrack"],
    "Synthwave": [],
    "Techno": ["techno", "minimal", "techno, minimal"],
    "Trance": ["trance"],
    "Trap": [],
}

NOTES = {
    "Acoustic": "FMA has no 'Acoustic'; uses its acoustic-leaning folk genres.",
    "Bass Music": "Umbrella for dubstep and its relatives; the local 'bass' tag included.",
    "EDM": "FMA 'Dance' is the closest; it is broader than festival EDM.",
    "Electro": "FMA has no 'Electro'; Electro-Punk (electroclash) is the nearest.",
    "Hardcore": "Electronic hardcore: FMA 'Breakcore - Hard', not punk hardcore.",
    "Lo-Fi": "Lo-fi hip-hop beats: FMA 'Hip-Hop Beats', not FMA's lo-fi rock.",
    "Other": "Not a genre: the pooled median of every track in the other tables.",
    "Synthwave": "FMA has no 'Synthwave'; Synth Pop and New Wave are its ancestors.",
}

# Fewer tracks than this and a genre is reported as thin and not shipped as its own table.
MIN_TRACKS = 30
# Per source, at most this many tracks per genre and per artist within a genre.
MAX_PER_GENRE = 250
MAX_PER_ARTIST = 3
# Share of artists held out per genre for the validation (never in the table).
HELD_OUT_SHARE = 0.15
