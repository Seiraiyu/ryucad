FROM debian:trixie-slim

ARG USERNAME=dev

# OCCT is only for the `occt` comparison in ryukei-bench; the default
# build never links it. Debian's 7.8 packages put a header the meshing
# code needs (NCollection_AliasedArray.hxx) in the visualization package;
# the data exchange package is for reading and writing STEP, and OCAF's
# for XDE, which reads ryucad's colours (ryucad 24.B).
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        build-essential ca-certificates curl git less pkg-config procps sudo unzip \
        libocct-foundation-dev libocct-modeling-data-dev libocct-modeling-algorithms-dev \
        libocct-visualization-dev libocct-data-exchange-dev libocct-ocaf-dev libtbb-dev \
    && rm -rf /var/lib/apt/lists/*

# Mesa's software Vulkan (lavapipe): the container has no GPU, and
# ryucad-app's tests draw.
RUN apt-get update \
    && apt-get install -y --no-install-recommends mesa-vulkan-drivers libvulkan1 \
    && rm -rf /var/lib/apt/lists/*

# KiCad 9.0.8 (trixie-backports), only to export ryudfm's ODB++ corpus
# (scripts/fetch-dfm-corpus.sh; crates/ryudfm/tests/corpus/pinned.txt names
# the version). Its one package from backports is pinned by SHA-256 in
# .devcontainer/debs.txt, from a fixed snapshot.debian.org date so it can't
# move or vanish, and installed as a file: its dependencies come from
# trixie, and apt never reads the snapshot service, whose 503s failed the
# release gate (#557). The package is taken from .devcontainer/debs/ when
# it is there (full.yml restores it from an Actions cache), else fetched
# with retries. Lato is the font two pinned boards' text is set in: without
# it KiCad substitutes another and their silkscreen changes.
RUN --mount=type=bind,source=.devcontainer,target=/tmp/dc,rw \
    sh /tmp/dc/fetch-debs.sh /tmp/dc/debs \
    && apt-get -o Acquire::Retries=5 update \
    && apt-get -o Acquire::Retries=5 install -y --no-install-recommends \
        /tmp/dc/debs/kicad_9.0.8+dfsg-1~bpo13+1_$(dpkg --print-architecture).deb fonts-lato=2.015-1 \
    && rm -rf /var/lib/apt/lists/* \
    && kicad-cli version

# SMLib, the kernel in NVIDIA's USD BRep (Apache-2.0), is only for the
# `smlib` comparison in ryukei-bench. Its kernel builds on its own (no
# OpenUSD, no Packman): compile it at a pinned commit into
# /usr/local/lib/libsmlib.so with headers in /usr/local/include/smlib.
ARG USD_BREP_COMMIT=c9c5979f04cea8c38213004d4f04df0dcfb40d05
RUN mkdir /tmp/usd-brep && cd /tmp/usd-brep \
    && git init -q && git remote add origin https://github.com/NVIDIA-Omniverse/usd-brep \
    && git fetch -q --depth 1 origin ${USD_BREP_COMMIT} && git checkout -q FETCH_HEAD \
    && mkdir obj && ls source/SMLib/src/*.cpp | xargs -P "$(nproc)" -I{} sh -c \
        'g++ -std=c++17 -O2 -fPIC -w -Isource/SMLib/inc -c {} -o obj/$(basename {} .cpp).o' \
    && g++ -shared -o /usr/local/lib/libsmlib.so obj/*.o -ltbb -ltbbmalloc -Wl,--no-undefined \
    && cp -r source/SMLib/inc /usr/local/include/smlib \
    && mkdir -p /usr/local/share/doc/smlib && cp LICENSE THIRD_PARTY_NOTICES.md /usr/local/share/doc/smlib/ \
    && ldconfig && cd / && rm -rf /tmp/usd-brep

# lib3mf, the 3MF Consortium's reference library (BSD-2-Clause), is only
# for ryukei-bench's `formats` references, which read every 3MF ryucad
# writes. Debian packages 1.8, older than 3MF core 1.3, so build a pinned
# release into /usr/local: the library in lib, its C++ binding headers in
# include/lib3mf.
ARG LIB3MF_VERSION=2.5.0
ARG LIB3MF_SHA256=46914f7c7a82ee0839fdd09b339daf621540d5c8d8904b2a0449fd67353dd7cb
RUN apt-get update \
    && apt-get install -y --no-install-recommends cmake \
    && rm -rf /var/lib/apt/lists/* \
    && mkdir /tmp/lib3mf && cd /tmp/lib3mf \
    && curl -sSfLo src.zip https://github.com/3MFConsortium/lib3mf/releases/download/v${LIB3MF_VERSION}/lib3mf-${LIB3MF_VERSION}-source-with-submodules.zip \
    && echo "${LIB3MF_SHA256}  src.zip" | sha256sum -c - \
    && unzip -q src.zip \
    && cmake -S . -B build -DCMAKE_BUILD_TYPE=Release -DLIB3MF_TESTS=OFF -DCMAKE_INSTALL_PREFIX=/usr/local >/dev/null \
    && cmake --build build -j"$(nproc)" >/dev/null \
    && cmake --install build >/dev/null \
    && mkdir -p /usr/local/include/lib3mf /usr/local/share/doc/lib3mf \
    && cp /usr/local/include/Bindings/Cpp/*.hpp /usr/local/include/lib3mf/ \
    && rm -rf /usr/local/include/Bindings \
    && cp LICENSE /usr/local/share/doc/lib3mf/ \
    && ldconfig && cd / && rm -rf /tmp/lib3mf

# OpenUSD (PyPI's usd-core) and NVIDIA's usd-brep with its BrepArray
# validator are only for ryukei-bench's `usd` references, which open,
# validate and import every USD file ryucad writes into SMLib. usd-brep's
# wheels are CPython 3.12 only and trixie ships 3.13, so a pinned uv
# installs CPython 3.12 and the pinned packages into /opt/usd. usd-brep
# 1.0.1's omniSolid schema is SMLib's above (1.0.0's), unchanged. Its
# validator (usd-validation-nvidia 1.23) takes usd-core below 26.9.
ARG UV_VERSION=0.13.6
ARG USD_CORE_VERSION=26.8
ARG USD_VALIDATION_VERSION=1.23.0
ARG USD_BREP_VERSION=1.0.1
# ryukei-bench's dxf reference (plan 16.B): ezdxf, pure Python.
ARG EZDXF_VERSION=1.4.5
# ryukei-bench's xlsx reference (plan 50.D, question 2096): openpyxl, pure
# Python, reading the BOM workbooks ryupdm writes.
ARG OPENPYXL_VERSION=3.1.5
RUN apt-get update \
    && apt-get install -y --no-install-recommends python3-venv \
    && rm -rf /var/lib/apt/lists/* \
    && python3 -m venv /opt/uv \
    && /opt/uv/bin/pip install -q uv==${UV_VERSION} \
    && UV_PYTHON_INSTALL_DIR=/opt/uv/python /opt/uv/bin/uv venv -q -p 3.12 /opt/usd \
    && /opt/uv/bin/uv pip install -q --python /opt/usd \
        usd-core==${USD_CORE_VERSION} "usd-brep[validation]==${USD_BREP_VERSION}" \
        "usd-validation-nvidia[usd]==${USD_VALIDATION_VERSION}" \
        ezdxf==${EZDXF_VERSION} openpyxl==${OPENPYXL_VERSION} \
    && /opt/usd/bin/python -c "import usd_brep, pxr, brep_validator, ezdxf, openpyxl" \
    && chmod -R a+rX /opt/uv /opt/usd

# gerbv (GPL-2.0, C), only for ryueda's tests/gerbv.rs (design 732): a
# third-party Gerber and Excellon reader that reads every file `board
# export` writes and rasterizes it, standing in for a fabricator in CI.
# Verification only, never a product dependency. Its PNG export runs with
# no display; the image's build proves it on a one-flash file.
RUN apt-get update \
    && apt-get install -y --no-install-recommends gerbv \
    && rm -rf /var/lib/apt/lists/* \
    && gerbv --version \
    && printf '%%FSLAX46Y46*%%\n%%MOMM*%%\n%%ADD10C,1.000000*%%\nD10*\nX0Y0D03*\nM02*\n' > /tmp/smoke.gbr \
    && gerbv -x png -o /tmp/smoke.png --dpi=100 /tmp/smoke.gbr \
    && test -s /tmp/smoke.png \
    && rm -f /tmp/smoke.gbr /tmp/smoke.png

# xmllint (libxml2-utils, MIT), only for ryueda's tests/ipc2581.rs
# (design 1037): IPC-2581 files `board export --format ipc2581` writes,
# validated against the consortium's schema, which
# scripts/fetch-ipc2581.sh fetches pinned and never commits. Verification
# only, never a product dependency; the image's build checks it on a
# one-element schema.
RUN apt-get update \
    && apt-get install -y --no-install-recommends libxml2-utils \
    && rm -rf /var/lib/apt/lists/* \
    && printf '<a/>' > /tmp/a.xml \
    && printf '<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema"><xs:element name="a"/></xs:schema>' > /tmp/a.xsd \
    && xmllint --noout --schema /tmp/a.xsd /tmp/a.xml \
    && rm -f /tmp/a.xml /tmp/a.xsd

# ngspice 44.2 (BSD-3-Clause, trixie's own package, pinned), only for
# ryueda-bench's `ngspice` comparison (design 1144, question 1570): the
# netlists ryu-spice and `ryueda sim netlist` run, read by ngspice in
# batch mode and compared within stated tolerances. A reference, never a
# product dependency; the image's build runs it on a divider and checks
# it wrote a raw file.
RUN apt-get update \
    && apt-get install -y --no-install-recommends ngspice=44.2+ds-1 \
    && rm -rf /var/lib/apt/lists/* \
    && ngspice -v \
    && printf 'divider\nv1 a 0 1\nr1 a b 1k\nr2 b 0 1k\n.op\n.end\n' > /tmp/s.cir \
    && cd /tmp && ngspice -b -r /tmp/s.raw /tmp/s.cir \
    && test -s /tmp/s.raw \
    && rm -f /tmp/s.cir /tmp/s.raw

# scikit-rf 1.6.2 (BSD-3-Clause, trixie's own package, pinned), only for
# ryueda-bench's `skrf` comparison (design 1144, question 1570; ryueda
# 12.D): the Touchstone files ryu-si writes, read, cascaded, connected,
# renormalized and seen in mixed mode by scikit-rf and compared within
# stated tolerances. A reference, never a product dependency; the image's
# build checks it imports.
RUN apt-get update \
    && apt-get install -y --no-install-recommends python3-scikit-rf=1.6.2-1 \
    && rm -rf /var/lib/apt/lists/* \
    && python3 -c "import skrf; assert skrf.__version__ == '1.6.2', skrf.__version__"

RUN useradd -m -s /bin/bash ${USERNAME} \
    && echo "${USERNAME} ALL=(ALL) NOPASSWD:ALL" > /etc/sudoers.d/${USERNAME}

USER ${USERNAME}
ENV PATH="/home/${USERNAME}/.cargo/bin:${PATH}"

# Install the toolchain pinned in rust-toolchain.toml so the image matches native builds.
COPY --chown=${USERNAME} rust-toolchain.toml /tmp/toolchain/rust-toolchain.toml
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain none --profile minimal \
    && cd /tmp/toolchain && rustup toolchain install \
    && mkdir -p /home/${USERNAME}/.cargo/registry /home/${USERNAME}/.cargo/git
