package dev.airlink.client.screen;

import dev.airlink.client.AirlinkClient;
import dev.airlink.client.BridgeClient;
import dev.airlink.client.mixin.JoinMultiplayerScreenAccessor;
import net.minecraft.client.gui.GuiGraphics;
import net.minecraft.client.gui.components.Button;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.gui.screens.multiplayer.JoinMultiplayerScreen;
import net.minecraft.network.chat.Component;

import java.util.List;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicBoolean;

/** The Airlink page in the game: every Minecraft server of the panel, with Join and Manage. */
public final class AirlinkServersScreen extends Screen {
	private static final int PER_PAGE = 6;
	private static final ExecutorService IO = Executors.newFixedThreadPool(1, r -> {
		Thread t = new Thread(r, "airlink-servers");
		t.setDaemon(true);
		return t;
	});
	private static final int PAGE_Y = 60;
	private static final int ROW_H = 38;

	private final Screen parent;
	private final AtomicBoolean loading = new AtomicBoolean();
	private volatile List<BridgeClient.Server> fetched;
	private volatile String fetchError;
	private volatile boolean done;
	private List<BridgeClient.Server> snapshot;
	private String error;
	private int page;
	private int ticks;

	public AirlinkServersScreen(Screen parent) {
		super(Component.literal("Airlink servers"));
		// Closing must make a fresh server list, so the injected servers are pinged and saved nothing.
		this.parent = parent instanceof JoinMultiplayerScreen join
			? ((JoinMultiplayerScreenAccessor) join).airlink$getLastScreen()
			: parent;
	}

	@Override
	protected void init() {
		if (this.snapshot == null) this.snapshot = AirlinkClient.servers();
		List<BridgeClient.Server> list = this.snapshot;
		int pages = Math.max(1, (list.size() + PER_PAGE - 1) / PER_PAGE);
		this.page = Math.max(0, Math.min(this.page, pages - 1));
		int cx = this.width / 2;
		for (int i = 0; i < PER_PAGE; i++) {
			int index = this.page * PER_PAGE + i;
			if (index >= list.size()) break;
			BridgeClient.Server s = list.get(index);
			int y = PAGE_Y + i * ROW_H;
			String label = s.name().isBlank() ? "Airlink server" : s.name();
			if (label.length() > 34) label = label.substring(0, 33) + "…";
			this.addRenderableWidget(Button.builder(Component.literal(label), b -> {
				if (this.minecraft != null) this.minecraft.setScreen(new AirlinkServerScreen(this, s));
			}).bounds(cx - 200, y, 310, 20).build());
			this.addRenderableWidget(Button.builder(Component.literal("Join"), b -> {
				if (this.minecraft != null) AirlinkClient.join(this.minecraft, s.name(), s.address());
			}).bounds(cx + 116, y, 84, 20).build());
		}
		this.addRenderableWidget(Button.builder(Component.literal("Back"), b -> this.onClose())
			.bounds(cx - 160, this.height - 28, 100, 20).build());
		this.addRenderableWidget(Button.builder(Component.literal("Refresh"), b -> this.refreshOnce())
			.bounds(cx - 50, this.height - 28, 100, 20).build());
		if (pages > 1) {
			Button prev = Button.builder(Component.literal("‹"), b -> {
				this.page = Math.max(0, this.page - 1);
				this.rebuildWidgets();
			}).bounds(cx + 60, this.height - 28, 30, 20).build();
			Button next = Button.builder(Component.literal("›"), b -> {
				this.page++;
				this.rebuildWidgets();
			}).bounds(cx + 100, this.height - 28, 30, 20).build();
			prev.active = this.page > 0;
			next.active = this.page < pages - 1;
			this.addRenderableWidget(prev);
			this.addRenderableWidget(next);
		}
		this.refreshOnce();
	}

	private void refreshOnce() {
		if (!this.loading.compareAndSet(false, true)) return;
		CompletableFuture.runAsync(() -> {
			try {
				this.fetched = BridgeClient.servers();
				this.fetchError = null;
			} catch (Exception e) {
				this.fetchError = message(e);
			} finally {
				this.done = true;
				this.loading.set(false);
			}
		}, IO);
	}

	private static String message(Exception e) {
		return e.getMessage() == null || e.getMessage().isBlank() ? "The Airlink desktop app is not reachable." : e.getMessage();
	}

	@Override
	public void tick() {
		if (++this.ticks % 100 == 0) this.refreshOnce();
		if (this.done) {
			this.done = false;
			if (this.fetched != null) this.snapshot = this.fetched;
			this.error = this.fetchError;
			this.fetched = null;
			this.rebuildWidgets();
		}
	}

	@Override
	public void render(GuiGraphics g, int mouseX, int mouseY, float partialTick) {
		super.render(g, mouseX, mouseY, partialTick);
		int cx = this.width / 2;
		g.drawCenteredString(this.font, this.title, cx, 14, 0xFFFFFF);
		g.drawCenteredString(this.font, Component.literal("Minecraft servers of your Airlink panel"), cx, 30, 0xA0A0A0);
		List<BridgeClient.Server> list = this.snapshot == null ? List.of() : this.snapshot;
		if (list.isEmpty()) {
			g.drawCenteredString(this.font, Component.literal("No Minecraft servers found."), cx, this.height / 2 - 16, 0xFFFFFF);
			if (this.error != null) {
				String msg = this.error.length() > 70 ? this.error.substring(0, 69) + "…" : this.error;
				g.drawCenteredString(this.font, Component.literal(msg), cx, this.height / 2 + 4, 0xFF8080);
			} else {
				g.drawCenteredString(this.font, Component.literal("Turn on Minecraft in Airlink Desktop and connect a panel that has a Minecraft server."), cx, this.height / 2 + 4, 0xA0A0A0);
			}
		}
		for (int i = 0; i < PER_PAGE; i++) {
			int index = this.page * PER_PAGE + i;
			if (index >= list.size()) break;
			BridgeClient.Server s = list.get(index);
			int y = PAGE_Y + i * ROW_H;
			String sub = s.address() + " · " + s.status() + " · " + AirlinkClient.softwareLabel(s) + (s.players() > 0 ? " · " + s.players() + " online" : "");
			g.drawString(this.font, Component.literal(sub), cx - 198, y + 22, 0xA0A0A0);
		}
	}

	@Override
	public void onClose() {
		if (this.minecraft != null) this.minecraft.setScreen(this.parent);
	}
}
