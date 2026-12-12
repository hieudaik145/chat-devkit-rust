[TestClass]
public class ArithmeticTests
{
    [TestMethod]
    public void AdditionUsesRealApplicationCode()
    {
        Assert.AreEqual(4, Arithmetic.Add(2, 2));
    }
}
