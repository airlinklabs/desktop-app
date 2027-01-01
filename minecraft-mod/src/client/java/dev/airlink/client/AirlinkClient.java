package dev.airlink.client;

import dev.airlink.client.mixin.JoinMultiplayerScreenAccessor;
import dev.airlink.client.screen.AirlinkServerScreen;
import dev.airlink.client.screen.AirlinkServersScreen;
import net.fabricmc.api.ClientModInitializer;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.screens.ConnectScreen;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.gui.screens.TitleScreen;
import net.minecraft.client.gui.screens.multiplayer.JoinMultiplayerScreen;
import net.minecraft.client.multiplayer.ServerData;
import net.minecraft.client.multiplayer.ServerList;
import net.minecraft.client.multiplayer.resolver.ServerAddress;

import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.CopyOnWriteArrayList;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Entry point of the client mod.
 *
 * The mod only reads. Servers and join requests come from the local bridge of the Airlink desktop app,
 * which holds the panel login. The server list injects the Airlink servers while the multiplayer screen is
 * open and removes them again before the screen saves its list.
 */
public final class AirlinkClient implements ClientModInitializer {
	public static final String MOD_ID = "airlink";
	private static final ExecutorService IO = Executors.newFixedThreadPool(2, r -> {
		Thread t = new Thread(r, "airlink-bridge");
		t.setDaemon(true);
		return t;
	});

	private static volatile List<BridgeClient.Server> servers = List.of();
	private static volatile int version = 0;
	private static int injectedVersion = -1;
	/** Also read where the game saves lists, which is another thread. */
	private static final List<ServerData> injected = new CopyOnWriteArrayList<>();
	private static volatile BridgeClient.Join pendingJoin;
	private static volatile String lastError;
	private static volatile String lastListError;
	private static final AtomicBoolean refreshing = new AtomicBoolean();
	private static final AtomicBoolean checkingJoin = new AtomicBoolean();
	private static int ticks;

	@Override
	public void onInitializeClient() {
		ClientTickEvents.END_CLIENT_TICK.register(AirlinkClient::tick);
	}

	public static List<BridgeClient.Server> servers() {
		return servers;
	}

	public static String lastError() {
		return lastError == null ? lastListError : lastError;
	}

	/** Called when the multiplayer screen has loaded its list, before it is drawn and pinged. */
	public static void inject(ServerList list) {
		remove(list);
		for (BridgeClient.Server s : servers) {
			if (!validAddress(s.address())) continue;
			ServerData d = new ServerData(s.name().isBlank() ? "Airlink server" : s.name() + " §7[Airlink]", s.address(), ServerData.Type.OTHER);
			list.add(d, false);
			injected.add(d);
		}
		injectedVersion = version;
	}

	/** The next tick makes a new multiplayer screen with the Airlink servers. */
	public static void buildAgain() {
		if (!servers.isEmpty()) injectedVersion = -1;
	}

	/** Called before the multiplayer screen saves its list, so Airlink servers never land in servers.dat. */
	public static void remove(ServerList list) {
		for (ServerData d : injected) list.remove(d);
		injected.clear();
	}

	/** Takes the Airlink servers out of this list while it is saved. Returns the ones that were in it. */
	public static List<ServerData> hide(ServerList list) {
		List<ServerData> out = new ArrayList<>();
		for (int i = 0; i < list.size(); i++) if (injected.contains(list.get(i))) out.add(list.get(i));
		for (ServerData d : out) list.remove(d);
		return out;
	}

	/** The screen was opened again with the same list, for example after a refresh in the server list. */
	public static boolean needsRefresh() {
		return injectedVersion != version;
	}

	private static boolean validAddress(String address) {
		if (address == null || address.isBlank()) return false;
		try {
			ServerAddress a = ServerAddress.parseString(address);
			return a.getPort() > 0 && a.getPort() <= 65535;
		} catch (Exception e) {
			return false;
		}
	}

	public static void join(Minecraft mc, String name, String address) {
		if (!validAddress(address)) return;
		try {
			if (mc.level != null) {
				mc.level.disconnect();
				mc.disconnect();
			}
			// Where "Back" leads to if the server does not let the player in
			Screen back = mc.screen instanceof AirlinkServersScreen || mc.screen instanceof AirlinkServerScreen
				? mc.screen
				: new JoinMultiplayerScreen(new TitleScreen());
			ServerData data = new ServerData(name == null || name.isBlank() ? "Airlink server" : name, address, ServerData.Type.OTHER);
			ConnectScreen.startConnecting(back, mc, ServerAddress.parseString(address), data, false, null);
		} catch (Exception e) {
			lastError = "Could not connect to " + address + ": " + e.getMessage();
		}
	}

	/** Somebody chose a server in the app, so the game goes there from everywhere, except while it loads or connects. */
	private static boolean canAutoJoin(Minecraft mc) {
		if (mc.getOverlay() != null || mc.screen instanceof ConnectScreen) return false;
		return mc.level == null ? mc.screen != null : mc.player != null;
	}

	/** Only these show in the server list. Numbers of players change all the time and must not build it again. */
	private static List<String> shown(List<BridgeClient.Server> list) {
		return list.stream().map(s -> s.name() + "\n" + s.address()).toList();
	}

	private static void refreshServers() {
		if (!refreshing.compareAndSet(false, true)) return;
		CompletableFuture.runAsync(() -> {
			try {
				List<BridgeClient.Server> next = BridgeClient.servers();
				boolean changed = !shown(next).equals(shown(servers));
				servers = next;
				if (changed) version++;
				lastListError = null;
				lastError = null;
			} catch (Exception e) {
				lastListError = e.getMessage() == null ? "The Airlink desktop app is not reachable." : e.getMessage();
			} finally {
				refreshing.set(false);
			}
		}, IO);
	}

	private static void pollJoin() {
		if (!checkingJoin.compareAndSet(false, true)) return;
		CompletableFuture.runAsync(() -> {
			try {
				BridgeClient.Join j = BridgeClient.takeJoin();
				if (j != null) pendingJoin = j;
				lastError = null;
			} catch (Exception e) {
				lastListError = e.getMessage() == null ? "The Airlink desktop app is not reachable." : e.getMessage();
			} finally {
				checkingJoin.set(false);
			}
		}, IO);
	}

	private static void tick(Minecraft mc) {
		ticks++;
		// The app asks the panel for each of these, so not more often than needed.
		if (ticks % 100 == 20 && mc.level == null) refreshServers();
		// New servers arrived from the bridge while the multiplayer list is open: build the list again with them.
		if (mc.screen instanceof JoinMultiplayerScreen js && needsRefresh()) {
			mc.setScreen(new JoinMultiplayerScreen(((JoinMultiplayerScreenAccessor) js).airlink$getLastScreen()));
			return;
		}
		BridgeClient.Join j = pendingJoin;
		if (j != null && canAutoJoin(mc)) {
			pendingJoin = null;
			join(mc, j.name(), j.address());
			return;
		}
		if (ticks % 10 == 0 && canAutoJoin(mc) && pendingJoin == null) pollJoin();
	}

	public static void refreshNow() {
		refreshServers();
	}

	/** Lowercase software name, or "minecraft" when the panel could not tell. */
	public static String softwareLabel(BridgeClient.Server s) {
		String software = s.software() == null ? "" : s.software().trim().toLowerCase(Locale.ROOT);
		return software.isEmpty() ? "Minecraft" : software;
	}
}
