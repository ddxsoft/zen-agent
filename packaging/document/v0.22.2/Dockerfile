FROM python:3.12-slim@sha256:a6e34c598f2467ed0e9a8d349809fcd8b5c603269512df273a0bb1784edc11b1 AS build
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl xz-utils cmake ninja-build g++ pkg-config libpng-dev libfreetype-dev libfontconfig1-dev libjpeg-dev libopenjp2-7-dev liblcms2-dev libtiff-dev libboost-container-dev && rm -rf /var/lib/apt/lists/*
WORKDIR /src
RUN curl -fL --retry 3 https://poppler.freedesktop.org/poppler-26.07.0.tar.xz -o poppler.tar.xz && echo '304832f48f8a47fdca90c6b6d1f684e68f37c10c9a0726f345f4ca9df4ca01e2  poppler.tar.xz' | sha256sum -c - && tar xf poppler.tar.xz
RUN cmake -S poppler-26.07.0 -B build -G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/opt/poppler -DENABLE_UNSTABLE_API_ABI_HEADERS=OFF -DENABLE_CPP=OFF -DENABLE_GLIB=OFF -DENABLE_QT5=OFF -DENABLE_QT6=OFF -DENABLE_LIBCURL=OFF -DENABLE_NSS3=OFF -DENABLE_GPGME=OFF -DENABLE_BOOST=OFF -DENABLE_GOBJECT_INTROSPECTION=OFF -DBUILD_GTK_TESTS=OFF -DBUILD_QT5_TESTS=OFF -DBUILD_QT6_TESTS=OFF -DBUILD_CPP_TESTS=OFF -DENABLE_UTILS=ON && cmake --build build -j 2 && cmake --install build
RUN curl -fL --retry 3 https://github.com/typst/typst/releases/download/v0.15.1/typst-x86_64-unknown-linux-musl.tar.xz -o typst.tar.xz && echo 'a6d077d0a95eed5a2eba715b2dae06be954f624ccbf85758a03f389ded33118c  typst.tar.xz' | sha256sum -c - && tar xf typst.tar.xz && cp typst-x86_64-unknown-linux-musl/typst /usr/local/bin/typst
RUN mkdir -p /opt/fonts && curl -fL --retry 3 https://raw.githubusercontent.com/notofonts/noto-cjk/f8d157532fbfaeda587e826d4cd5b21a49186f7c/Sans/OTF/SimplifiedChinese/NotoSansCJKsc-Regular.otf -o /opt/fonts/NotoSansCJKsc-Regular.otf && curl -fL --retry 3 https://raw.githubusercontent.com/notofonts/noto-cjk/f8d157532fbfaeda587e826d4cd5b21a49186f7c/Sans/OTF/SimplifiedChinese/NotoSansCJKsc-Bold.otf -o /opt/fonts/NotoSansCJKsc-Bold.otf && curl -fL --retry 3 https://raw.githubusercontent.com/notofonts/noto-cjk/f8d157532fbfaeda587e826d4cd5b21a49186f7c/Sans/LICENSE -o /opt/fonts/LICENSE && cd /opt/fonts && echo '2c76254f6fc379fddfce0a7e84fb5385bb135d3e399294f6eeb6680d0365b74b  NotoSansCJKsc-Regular.otf' | sha256sum -c - && echo 'b5f0d1a190a7f9b43c310a8850630af12553df32c4c050543f9059732d9b4c0a  NotoSansCJKsc-Bold.otf' | sha256sum -c - && echo '6a73f9541c2de74158c0e7cf6b0a58ef774f5a780bf191f2d7ec9cc53efe2bf2  LICENSE' | sha256sum -c -

FROM python:3.12-slim@sha256:a6e34c598f2467ed0e9a8d349809fcd8b5c603269512df273a0bb1784edc11b1 AS runtime
RUN apt-get update && apt-get install -y --no-install-recommends libpng16-16 libfreetype6 libfontconfig1 libjpeg62-turbo libopenjp2-7 liblcms2-2 libtiff6 libstdc++6 && rm -rf /var/lib/apt/lists/*
COPY --from=build /opt/poppler /opt/poppler
COPY --from=build /usr/local/bin/typst /opt/document/typst
COPY --from=build /opt/fonts /opt/document/fonts
RUN echo /opt/poppler/lib > /etc/ld.so.conf.d/zen-document.conf && ldconfig && for tool in pdfinfo pdffonts pdftotext pdftoppm; do ln -s /opt/poppler/bin/$tool /opt/document/$tool; done && mkdir /input /output
COPY worker /opt/document/worker
COPY zen-agent-sandbox-init /usr/local/bin/zen-agent-sandbox-init
COPY report.typ /opt/document/report.typ
# Retain the verified filesystem without inheriting Python's environment.
# The executor's closed environment contract explicitly supplies PATH=.
FROM scratch
COPY --from=runtime / /
USER 65532:65532
WORKDIR /tmp
ENTRYPOINT ["/opt/document/worker"]
